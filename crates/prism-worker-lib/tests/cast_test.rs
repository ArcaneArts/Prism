//! Signed cast URLs: byte-exact streaming + ranged reads without a bearer header, single-file
//! scope enforcement, kids-profile rating enforcement (at creation and at stream time), expiry,
//! explicit revocation (`DELETE /api/v1/cast/links/{id}`) and automatic revocation on session
//! sign-out.

mod common;

use common::Harness;
use prism_protocol::{AuthResponse, CastLinkResponse, ProfileDto};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn empty_library() -> (tempfile::TempDir, Harness) {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    // The fixtures write both the file and its catalog row. Let the attachment scan
    // finish on the empty directory so it cannot insert the same path first.
    worker.wait_for_initial_scan().await;
    (media, worker)
}

async fn seed_movie(
    pool: &PgPool,
    library: Uuid,
    source: Uuid,
    media_dir: &std::path::Path,
    title: &str,
    rating: &str,
    payload: &[u8],
) -> (Uuid, Uuid) {
    let item = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, content_rating, duration_ms)
         VALUES ($1, $2, 'movie', 'watch', 'identified', $3, lower($3), $4, 120000)",
    )
    .bind(item)
    .bind(library)
    .bind(title)
    .bind(rating)
    .execute(pool)
    .await
    .unwrap();

    let obj = Uuid::now_v7();
    let rel = format!("{obj}.mp4");
    std::fs::write(media_dir.join(&rel), payload).unwrap();
    sqlx::query(
        "INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
         VALUES ($1, $2, $3, $3, $3, $4, 'ready')",
    )
    .bind(obj)
    .bind(source)
    .bind(&rel)
    .bind(payload.len() as i64)
    .execute(pool)
    .await
    .unwrap();

    let file = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, source_object_id, role, container, video_codec, audio_codec)
         VALUES ($1, $2, $3, 'primary', 'mp4', 'h264', 'aac')",
    )
    .bind(file)
    .bind(item)
    .bind(obj)
    .execute(pool)
    .await
    .unwrap();
    (item, file)
}

async fn login(h: &Harness, device: &str) -> AuthResponse {
    h.http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({
            "username": "admin",
            "password": "admin-password",
            "device_id": device,
            "device_name": device,
            "platform": "web",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switching_profiles_ends_only_the_sending_devices_casts() {
    let (media, worker) = empty_library().await;
    let pool = worker.worker.state.db.pool();
    let (movie, _) = seed_movie(
        pool,
        worker.library.id,
        worker.source.id,
        media.path(),
        "Late Night",
        "R",
        b"test movie",
    )
    .await;
    let kid = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "is_kids": true, "max_content_rating": "PG"}),
        )
        .await;
    let sender = login(&worker, "shared-tablet").await;
    let cast = json!({"item_id": movie, "receiver": "airplay"});
    let other: CastLinkResponse =
        serde_json::from_value(worker.post("/api/v1/cast/links", cast.clone()).await).unwrap();
    let original: CastLinkResponse = worker
        .http
        .post(format!("{}/api/v1/cast/links", worker.base))
        .bearer_auth(&sender.access_token)
        .json(&cast)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let refreshed: AuthResponse = worker
        .http
        .post(format!("{}/api/v1/auth/refresh", worker.base))
        .json(&json!({"refresh_token": sender.refresh_token}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let select = |body: Value| {
        worker
            .http
            .post(format!("{}/api/v1/me/profiles/select", worker.base))
            .bearer_auth(&refreshed.access_token)
            .json(&body)
            .send()
    };
    select(json!({"profile_id": null}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        reqwest::get(&original.url).await.unwrap().status(),
        StatusCode::OK
    );
    select(json!({"profile_id": kid["id"]}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let after_switch = reqwest::get(&original.url).await.unwrap().status();
    let revoke_other = worker
        .http
        .delete(format!("{}/api/v1/cast/links/{}", worker.base, other.id))
        .bearer_auth(&refreshed.access_token)
        .send()
        .await
        .unwrap()
        .status();
    select(json!({"profile_id": null, "password": "admin-password"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let after_return = reqwest::get(&original.url).await.unwrap().status();
    let other_device = reqwest::get(&other.url).await.unwrap().status();
    assert_eq!(
        (after_switch, revoke_other, after_return, other_device),
        (
            StatusCode::UNAUTHORIZED,
            StatusCode::NOT_FOUND,
            StatusCode::UNAUTHORIZED,
            StatusCode::OK
        )
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cast_links_enforce_scope_expiry_revocation_and_kids_limits() {
    let (media, h) = empty_library().await;
    let pool = h.worker.state.db.pool().clone();

    let bytes_a: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    let bytes_b: Vec<u8> = (0..2048).map(|i| ((i * 7) % 253) as u8).collect();
    let (movie_a, _file_a) = seed_movie(
        &pool,
        h.library.id,
        h.source.id,
        media.path(),
        "Family Adventure",
        "G",
        &bytes_a,
    )
    .await;
    let (movie_b, file_b) = seed_movie(
        &pool,
        h.library.id,
        h.source.id,
        media.path(),
        "Midnight Noir",
        "R",
        &bytes_b,
    )
    .await;

    // Saved progress populates start_ms on the cast link.
    h.http
        .put(format!("{}/api/v1/progress/{movie_a}", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"position_ms": 42_000, "percent_complete": 0.35}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Scope check: asking for movie_a with movie_b's file_id fails with 404.
    let bad_scope = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"item_id": movie_a, "media_file_id": file_b, "receiver": "chromecast"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_scope.status(), StatusCode::NOT_FOUND);

    // Mint a valid Chromecast link for movie_a.
    let link_res = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"item_id": movie_a, "receiver": "chromecast"}))
        .send()
        .await
        .unwrap();
    assert_eq!(link_res.status(), StatusCode::CREATED);
    let link: CastLinkResponse = link_res.json().await.unwrap();
    assert!(
        link.url.starts_with(&h.base),
        "expected absolute url, got {}",
        link.url
    );
    assert_eq!(link.content_type, "video/mp4");
    assert_eq!(link.title, "Family Adventure");
    assert_eq!(link.start_ms, Some(42_000));
    assert_eq!(link.duration_ms, Some(120_000));

    // Receiver fetches without any Authorization header: HEAD, full GET, and Range GET.
    let head = h.http.head(&link.url).send().await.unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(
        head.headers()
            .get(header::CONTENT_LENGTH)
            .unwrap()
            .to_str()
            .unwrap(),
        bytes_a.len().to_string()
    );

    let full = h.http.get(&link.url).send().await.unwrap();
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.bytes().await.unwrap().as_ref(), bytes_a.as_slice());

    let ranged = h
        .http
        .get(&link.url)
        .header(header::RANGE, "bytes=100-199")
        .send()
        .await
        .unwrap();
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(ranged.bytes().await.unwrap().as_ref(), &bytes_a[100..200]);

    // Token cannot be used as a bearer token on normal worker endpoints (strictly cast-scoped).
    let token_str = link.url.rsplit('/').next().unwrap();
    let misuse = h
        .http
        .get(format!("{}/api/v1/stream/{file_b}", h.base))
        .bearer_auth(token_str)
        .send()
        .await
        .unwrap();
    assert_eq!(misuse.status(), StatusCode::UNAUTHORIZED);

    // Explicit revocation: DELETE /api/v1/cast/links/{id} invalidates the URL immediately.
    let del = h
        .http
        .delete(format!("{}/api/v1/cast/links/{}", h.base, link.id))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        h.http.get(&link.url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Expiry: an expired link answers 401.
    let exp_link: CastLinkResponse = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"item_id": movie_a, "receiver": "airplay"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    sqlx::query("UPDATE cast_links SET expires_at = NOW() - INTERVAL '5 seconds' WHERE id = $1")
        .bind(exp_link.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        h.http.get(&exp_link.url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Session logout revocation: signing out the session that minted a cast link kills it.
    let sess = login(&h, "cast-phone").await;
    let sess_link: CastLinkResponse = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&sess.access_token)
        .json(&json!({"item_id": movie_a, "receiver": "chromecast"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        h.http.get(&sess_link.url).send().await.unwrap().status(),
        StatusCode::OK
    );
    h.http
        .post(format!("{}/api/v1/auth/logout", h.base))
        .bearer_auth(&sess.access_token)
        .json(&json!({"refresh_token": sess.refresh_token}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        h.http.get(&sess_link.url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Kids profile limits: a G profile cannot mint a link for an R movie, and tightening a
    // profile's rating mid-cast stops an existing link from streaming.
    let kid: ProfileDto = h
        .http
        .post(format!("{}/api/v1/me/profiles", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"name": "Kid", "is_kids": true, "max_content_rating": "PG-13"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kid_sess = login(&h, "kid-cast").await;
    let _: Value = h
        .http
        .post(format!("{}/api/v1/me/profiles/select", h.base))
        .bearer_auth(&kid_sess.access_token)
        .json(&json!({"profile_id": kid.id, "pin": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let r_attempt = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&kid_sess.access_token)
        .json(&json!({"item_id": movie_b, "receiver": "chromecast"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r_attempt.status(), StatusCode::NOT_FOUND);

    // Mint a PG-13 movie on the PG-13 profile, then tighten the profile to G -> stream answers 401.
    let (pg13_movie, _) = seed_movie(
        &pool,
        h.library.id,
        h.source.id,
        media.path(),
        "Teen Quest",
        "PG-13",
        &bytes_b,
    )
    .await;
    let kid_link: CastLinkResponse = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&kid_sess.access_token)
        .json(&json!({"item_id": pg13_movie, "receiver": "chromecast"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        h.http.get(&kid_link.url).send().await.unwrap().status(),
        StatusCode::OK
    );
    h.http
        .put(format!("{}/api/v1/me/profiles/{}", h.base, kid.id))
        .bearer_auth(&h.token)
        .json(&json!({"name": "Kid", "is_kids": true, "max_content_rating": "G"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        h.http.get(&kid_link.url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    h.worker.shutdown().await;
}

/// Seeds an SRT sidecar on `item` and returns its media file ID.
async fn seed_subtitle(
    pool: &PgPool,
    item: Uuid,
    source: Uuid,
    media_dir: &std::path::Path,
    srt: &str,
) -> Uuid {
    let obj = Uuid::now_v7();
    let rel = format!("{obj}.en.srt");
    std::fs::write(media_dir.join(&rel), srt).unwrap();
    sqlx::query(
        "INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
         VALUES ($1, $2, $3, $3, $3, $4, 'ready')",
    )
    .bind(obj)
    .bind(source)
    .bind(&rel)
    .bind(srt.len() as i64)
    .execute(pool)
    .await
    .unwrap();
    let file = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, source_object_id, role, language, is_default)
         VALUES ($1, $2, $3, 'subtitle', 'en', true)",
    )
    .bind(file)
    .bind(item)
    .bind(obj)
    .execute(pool)
    .await
    .unwrap();
    file
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cast_links_carry_token_scoped_webvtt_subtitles() {
    let (media, h) = empty_library().await;
    let pool = h.worker.state.db.pool().clone();
    let payload: Vec<u8> = (0..2048).map(|i| (i % 251) as u8).collect();
    let (movie, movie_file) = seed_movie(
        &pool,
        h.library.id,
        h.source.id,
        media.path(),
        "Subtitled",
        "PG",
        &payload,
    )
    .await;
    let (other, _) = seed_movie(
        &pool,
        h.library.id,
        h.source.id,
        media.path(),
        "Other",
        "PG",
        &payload,
    )
    .await;
    let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\nHello there\r\n";
    let sub = seed_subtitle(&pool, movie, h.source.id, media.path(), srt).await;
    let other_sub = seed_subtitle(&pool, other, h.source.id, media.path(), srt).await;

    let link: CastLinkResponse = h
        .http
        .post(format!("{}/api/v1/cast/links", h.base))
        .bearer_auth(&h.token)
        .json(&json!({"item_id": movie, "receiver": "chromecast"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(link.subtitles.len(), 1, "{:?}", link.subtitles);
    let track = &link.subtitles[0];
    assert_eq!(track.id, sub);
    assert_eq!(track.format, "vtt");
    assert_eq!(track.language.as_deref(), Some("en"));
    assert!(track.is_default);
    assert!(
        track.url.starts_with(&h.base) && track.url.contains("/api/v1/cast/subtitles/"),
        "{}",
        track.url
    );

    sqlx::query("UPDATE users SET max_bitrate_bps = 64000 WHERE username = 'admin'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        reqwest::get(&link.url).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    for (file, expected) in [(sub, StatusCode::OK), (movie_file, StatusCode::FORBIDDEN)] {
        let response = h
            .http
            .get(format!("{}/api/v1/stream/{file}", h.base))
            .bearer_auth(&h.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        if file == sub {
            assert_eq!(response.text().await.unwrap(), srt);
        }
    }

    // No bearer header: the token in the path is the credential, and SRT comes back as WebVTT.
    let res = reqwest::get(&track.url).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()[header::CONTENT_TYPE],
        "text/vtt; charset=utf-8"
    );
    let vtt = res.text().await.unwrap();
    assert!(vtt.starts_with("WEBVTT\n\n"), "{vtt}");
    assert!(vtt.contains("00:00:01.000 --> 00:00:02.500"), "{vtt}");
    assert!(vtt.contains("Hello there"), "{vtt}");

    // Another item's subtitle isn't reachable with this link.
    let foreign = track.url.replace(&sub.to_string(), &other_sub.to_string());
    assert_eq!(
        reqwest::get(&foreign).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );

    // Revoking the link ends subtitle access too.
    h.http
        .delete(format!("{}/api/v1/cast/links/{}", h.base, link.id))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        reqwest::get(&track.url).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    h.worker.shutdown().await;
}
