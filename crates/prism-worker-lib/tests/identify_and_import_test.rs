mod common;

use axum::extract::{Path, Query};
use axum::http::header;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use prism_core::{AccessMode, ContentType, DriverKind, ItemKind, WorkerRuntimeConfig};
use prism_crypto::{encrypt_all, PrismCryptFileKey};
use prism_protocol::{
    AuthResponse, BootstrapRequest, CompleteUploadPartDto, CompleteUploadRequest,
    CreateLibraryRequest, CreateSourceRequest, CreateStorageConnectionRequest, CreateUploadRequest,
    IdentifyCandidateDto, IdentifyItemRequest, IdentifyProbeRequest, IdentifyProbeResponse,
    LibraryDto, LibrarySourceAttachmentDto, MediaItemDetailDto, PendingObjectDto,
    PresignUploadPartResponse, ProviderSettingsDto, SourceDto, StorageConnectionDto,
    UploadSessionResponse, WatchHomeResponse,
};
use prism_worker_lib::PrismWorkerHandle;
use serde::Deserialize;

#[derive(Deserialize)]
struct SearchQ {
    query: Option<String>,
}

async fn start_mock_tmdb_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let base_for_routes = base.clone();

    // Minimal valid 1x1 PNG bytes for artwork caching test
    let tiny_png: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    let app = Router::new()
        .route(
            "/search/movie",
            get({
                let base_url = base_for_routes.clone();
                move |Query(q): Query<SearchQ>| {
                    let base_url = base_url.clone();
                    async move {
                        let term = q.query.unwrap_or_default().to_ascii_lowercase();
                        let results = if term.contains("big buck bunny") {
                            vec![serde_json::json!({
                                "id": 10378,
                                "title": "Big Buck Bunny",
                                "overview": "A giant gentle rabbit deals with three bullying rodents.",
                                "release_date": "2008-04-10",
                                "poster_path": format!("{base_url}/img/bbb.png"),
                                "backdrop_path": format!("{base_url}/img/bbb_bg.png"),
                                "popularity": 42.0
                            })]
                        } else if term.contains("night of the living dead") {
                            vec![serde_json::json!({
                                "id": 10331,
                                "title": "Night of the Living Dead",
                                "overview": "Classic public-domain horror film from 1968.",
                                "release_date": "1968-10-01",
                                "poster_path": format!("{base_url}/img/notld.png"),
                                "backdrop_path": format!("{base_url}/img/notld_bg.png"),
                                "popularity": 38.0
                            })]
                        } else {
                            vec![]
                        };
                        Json(serde_json::json!({ "results": results }))
                    }
                }
            }),
        )
        .route(
            "/search/tv",
            get({
                let base_url = base_for_routes.clone();
                move |Query(q): Query<SearchQ>| {
                    let base_url = base_url.clone();
                    async move {
                        let term = q.query.unwrap_or_default().to_ascii_lowercase();
                        let results = if term.contains("sherlock holmes") {
                            vec![serde_json::json!({
                                "id": 4999,
                                "name": "Sherlock Holmes",
                                "overview": "1954 classic detective television series.",
                                "first_air_date": "1954-10-18",
                                "poster_path": format!("{base_url}/img/sherlock.png"),
                                "backdrop_path": format!("{base_url}/img/sherlock_bg.png"),
                                "popularity": 25.0
                            })]
                        } else {
                            vec![]
                        };
                        Json(serde_json::json!({ "results": results }))
                    }
                }
            }),
        )
        .route(
            "/movie/{id}",
            get({
                let base_url = base_for_routes.clone();
                move |Path(id): Path<i64>| {
                    let base_url = base_url.clone();
                    async move {
                        if id == 10378 {
                            Json(serde_json::json!({
                                "id": 10378,
                                "title": "Big Buck Bunny",
                                "original_title": "Big Buck Bunny",
                                "overview": "A giant gentle rabbit deals with three bullying rodents.",
                                "release_date": "2008-04-10",
                                "runtime": 10,
                                "vote_average": 7.4,
                                "tagline": "Blender Open Movie",
                                "poster_path": format!("{base_url}/img/bbb.png"),
                                "backdrop_path": format!("{base_url}/img/bbb_bg.png"),
                                "genres": [{"name": "Animation"}, {"name": "Comedy"}]
                            }))
                        } else {
                            Json(serde_json::json!({
                                "id": 10331,
                                "title": "Night of the Living Dead",
                                "original_title": "Night of the Living Dead",
                                "overview": "Classic public-domain horror film from 1968.",
                                "release_date": "1968-10-01",
                                "runtime": 96,
                                "vote_average": 7.6,
                                "tagline": "They won't stay dead!",
                                "poster_path": format!("{base_url}/img/notld.png"),
                                "backdrop_path": format!("{base_url}/img/notld_bg.png"),
                                "genres": [{"name": "Horror"}]
                            }))
                        }
                    }
                }
            }),
        )
        .route(
            "/tv/{id}",
            get({
                let base_url = base_for_routes.clone();
                move |Path(id): Path<i64>| {
                    let base_url = base_url.clone();
                    async move {
                        Json(serde_json::json!({
                            "id": id,
                            "name": "Sherlock Holmes",
                            "original_name": "Sherlock Holmes",
                            "overview": "1954 classic detective television series.",
                            "first_air_date": "1954-10-18",
                            "vote_average": 7.8,
                            "status": "Ended",
                            "poster_path": format!("{base_url}/img/sherlock.png"),
                            "backdrop_path": format!("{base_url}/img/sherlock_bg.png"),
                            "genres": [{"name": "Mystery"}]
                        }))
                    }
                }
            }),
        )
        .route(
            "/tv/{id}/season/{season}/episode/{episode}",
            get({
                let base_url = base_for_routes.clone();
                move |Path((_id, season, episode)): Path<(i64, i32, i32)>| {
                    let base_url = base_url.clone();
                    async move {
                        Json(serde_json::json!({
                            "id": 9001,
                            "name": "The Case of the Cunningham Heritage",
                            "overview": "Sherlock Holmes investigates a mysterious inheritance.",
                            "air_date": "1954-10-18",
                            "season_number": season,
                            "episode_number": episode,
                            "runtime": 27,
                            "still_path": format!("{base_url}/img/ep1.png")
                        }))
                    }
                }
            }),
        )
        .route(
            "/img/{name}",
            get(move || {
                let bytes = tiny_png.clone();
                async move {
                    Response::builder()
                        .header(header::CONTENT_TYPE, "image/png")
                        .body(axum::body::Body::from(bytes))
                        .unwrap()
                }
            }),
        );

    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (base, task)
}

#[tokio::test]
async fn passive_identification_trickplay_and_import_all_flow() {
    let (tmdb_base, tmdb_task) = start_mock_tmdb_server().await;
    let data_dir = tempfile::tempdir().unwrap();
    let media_dir = tempfile::tempdir().unwrap();

    // Generate real tiny FFmpeg synthetic video fixtures so ffprobe + trickplay run for real!
    let status = std::process::Command::new("bash")
        .arg("../../tests/fixtures/generate_fixtures.sh")
        .arg(media_dir.path())
        .status()
        .expect("run generate_fixtures.sh");
    assert!(status.success());

    let cfg = WorkerRuntimeConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        data_dir: data_dir.path().to_path_buf(),
        database_url: None,
        display_name: "Cycle5 Identify Worker".into(),
        tmdb_api_base_url: Some(tmdb_base),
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
    };
    let handle = PrismWorkerHandle::start(cfg, None).await.unwrap();
    let base = format!("http://{}", handle.local_addr);
    let http = reqwest::Client::new();

    // Bootstrap & configure worker admin TMDB API key
    let admin: AuthResponse = http
        .post(format!("{base}/api/v1/auth/bootstrap"))
        .json(&BootstrapRequest {
            setup_token: None,
            username: "admin".into(),
            display_name: "Admin".into(),
            password: "admin-password".into(),
            worker_display_name: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    let prov: ProviderSettingsDto = http
        .put(format!("{base}/api/v1/admin/settings/providers"))
        .bearer_auth(&admin.access_token)
        .json(&ProviderSettingsDto {
            tmdb_configured: false,
            tmdb_api_key: Some("mock-tmdb-key-123".into()),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prov.tmdb_configured);
    assert!(prov.tmdb_api_key.is_none()); // Never echoed back

    // Attach local mixed drive as a source & library
    let local_src: SourceDto = http
        .post(format!("{base}/api/v1/admin/sources"))
        .bearer_auth(&admin.access_token)
        .json(&CreateSourceRequest {
            name: "Local Mixed".into(),
            driver_kind: DriverKind::LocalFs,
            storage_connection_id: None,
            encrypt_s3: Some(false),
            s3_filename_mode: None,
            root_path_or_prefix: media_dir.path().to_string_lossy().into_owned(),
            access_mode: AccessMode::ReadWrite,
            watch_enabled: Some(false),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    let lib: LibraryDto = http
        .post(format!("{base}/api/v1/admin/libraries"))
        .bearer_auth(&admin.access_token)
        .json(&CreateLibraryRequest {
            name: "Everything".into(),
            content_type: ContentType::Mixed,
            description: None,
            default_upload_source_id: Some(local_src.id),
            default_upload_subpath: None,
            sources: vec![LibrarySourceAttachmentDto {
                source_id: local_src.id,
                priority: 0,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: true,
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Wait for background ScanSource + ProbeObject + TMDB Identification + Trickplay jobs!
    let mut watch_home: WatchHomeResponse;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
    loop {
        watch_home = http
            .get(format!("{base}/api/v1/watch/home"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if !watch_home.recent_movies.is_empty() && !watch_home.recent_series.is_empty() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for background identification; got {watch_home:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    assert_eq!(watch_home.recent_movies[0].title, "Big Buck Bunny");
    assert_eq!(watch_home.recent_movies[0].year, Some(2008));
    let poster_id = watch_home.recent_movies[0].poster_artifact_id.unwrap();
    let poster = http
        .get(format!("{base}/api/v1/artifacts/{poster_id}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        poster.headers()[header::CACHE_CONTROL],
        "public, max-age=86400"
    );
    assert_eq!(watch_home.recent_series[0].title, "Sherlock Holmes");

    // Verify ffprobe + trickplay VTT/sprite artifacts were generated and are servable!
    let movie_url = format!("{base}/api/v1/items/{}", watch_home.recent_movies[0].id);
    let movie_detail = loop {
        let detail: MediaItemDetailDto = http
            .get(&movie_url)
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if detail.trickplay_vtt_artifact_id.is_some()
            && detail.trickplay_sprite_artifact_id.is_some()
        {
            break detail;
        }
        assert!(tokio::time::Instant::now() < deadline, "missing previews");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert_eq!(movie_detail.files[0].video_codec.as_deref(), Some("h264"));
    assert_eq!(movie_detail.files[0].width, Some(320));
    let vtt_id = movie_detail
        .trickplay_vtt_artifact_id
        .expect("trickplay vtt generated");
    let sprite_id = movie_detail.trickplay_sprite_artifact_id.unwrap();
    for (id, signature) in [(sprite_id, b"\xff\xd8\xff".as_slice()), (vtt_id, b"WEBVTT")] {
        let url = format!("{base}/api/v1/artifacts/{id}");
        let anonymous = http.get(&url).send().await.unwrap();
        assert_eq!(anonymous.status(), reqwest::StatusCode::UNAUTHORIZED);
        let response = http
            .get(&url)
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert!(response.bytes().await.unwrap().starts_with(signature));
    }

    // Verify `mystery_clip_01.mp4` remained in Pending/Uncategorized and can be manually identified!
    let pending: Vec<PendingObjectDto> = http
        .get(format!("{base}/api/v1/pending"))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mystery = pending
        .iter()
        .find(|p| p.filename == "mystery_clip_01.mp4")
        .expect("mystery_clip_01.mp4 should be in pending");

    // Search cover-art metadata for manual match
    let search_hits: Vec<IdentifyCandidateDto> = http
        .get(format!(
            "{base}/api/v1/identify/search?kind=movie&q=Night+of+the+Living+Dead"
        ))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(search_hits[0].title, "Night of the Living Dead");
    assert!(search_hits[0].poster_url.is_some());

    // Manually identify mystery_clip_01.mp4 -> moves into Watch tab without moving the file!
    http.post(format!(
        "{base}/api/v1/items/{}/identify",
        mystery.item_id.unwrap()
    ))
    .bearer_auth(&admin.access_token)
    .json(&IdentifyItemRequest {
        provider: search_hits[0].provider.clone(),
        external_id: search_hits[0].external_id.clone(),
        item_kind: ItemKind::Movie,
        title: Some(search_hits[0].title.clone()),
        year: search_hits[0].year,
        season_number: None,
        episode_number: None,
        person: None,
    })
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap();

    assert!(media_dir
        .path()
        .join("Unsorted/mystery_clip_01.mp4")
        .exists());

    // Test "Import All" pre-upload probe endpoint!
    let probe_good: IdentifyProbeResponse = http
        .post(format!("{base}/api/v1/identify/probe"))
        .bearer_auth(&admin.access_token)
        .json(&IdentifyProbeRequest {
            filename: "Big.Buck.Bunny.2008.1080p.mp4".into(),
            relative_path: None,
            size_bytes: Some(100_000),
            opensubtitles_hash: None,
            hint_kind: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(probe_good.confident_match.is_some());

    let probe_bad: IdentifyProbeResponse = http
        .post(format!("{base}/api/v1/identify/probe"))
        .bearer_auth(&admin.access_token)
        .json(&IdentifyProbeRequest {
            filename: "mystery_clip_01.mp4".into(),
            relative_path: None,
            size_bytes: Some(100_000),
            opensubtitles_hash: None,
            hint_kind: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(probe_bad.confident_match.is_none());

    // Optional Docker MinIO Encrypted S3 "Import All" Resumable Upload E2E!
    if let Ok(minio_ep) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") {
        let minio_access =
            std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
        let minio_secret =
            std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
        let bucket = format!("prism-import-{}", prism_core::new_id());
        // Create bucket on MinIO
        let s3_setup = prism_storage::S3Driver::new(prism_storage::S3Config {
            endpoint_url: Some(minio_ep.clone()),
            presign_public_endpoint_url: None,
            region: "us-east-1".into(),
            bucket: bucket.clone(),
            root_prefix: prism_core::RelPath::root(),
            path_style: true,
            credentials: prism_storage::S3Credentials {
                access_key_id: minio_access.clone(),
                secret_access_key: minio_secret.clone(),
            },
        });
        s3_setup.ensure_bucket().await.unwrap();

        let conn: StorageConnectionDto = http
            .post(format!("{base}/api/v1/admin/storage-connections"))
            .bearer_auth(&admin.access_token)
            .json(&CreateStorageConnectionRequest {
                name: "MinIO Test".into(),
                endpoint_url: Some(minio_ep.clone()),
                region: "us-east-1".into(),
                bucket: bucket.clone(),
                access_key_id: minio_access,
                secret_access_key: minio_secret,
                path_style: true,
                presign_public_endpoint_url: None,
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();

        let s3_src: SourceDto = http
            .post(format!("{base}/api/v1/admin/sources"))
            .bearer_auth(&admin.access_token)
            .json(&CreateSourceRequest {
                name: "Encrypted S3 Movies".into(),
                driver_kind: DriverKind::S3,
                storage_connection_id: Some(conn.id),
                encrypt_s3: Some(true),
                s3_filename_mode: None,
                root_path_or_prefix: "movies".into(),
                access_mode: AccessMode::ReadWrite,
                watch_enabled: Some(false),
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();

        let mp4_bytes = std::fs::read(
            media_dir
                .path()
                .join("Movies/Big Buck Bunny (2008)/Big.Buck.Bunny.2008.1080p.mp4"),
        )
        .unwrap();

        common::attach_upload_source(&http, &base, &admin.access_token, &lib, s3_src.id).await;
        let up_sess: UploadSessionResponse = http
            .post(format!("{base}/api/v1/uploads"))
            .bearer_auth(&admin.access_token)
            .json(&CreateUploadRequest {
                upload_id: None,
                target_library_id: Some(lib.id),
                target_source_id: s3_src.id,
                relative_path: "Night.of.the.Living.Dead.1968.mp4".into(),
                plaintext_size_bytes: mp4_bytes.len() as u64,
                chunk_size_bytes: None,
                conflict_policy: None,
                pre_identified: Some(IdentifyItemRequest {
                    provider: "tmdb".into(),
                    external_id: "10331".into(),
                    item_kind: ItemKind::Movie,
                    title: Some("Night of the Living Dead".into()),
                    year: Some(1968),
                    season_number: None,
                    episode_number: None,
                    person: None,
                }),
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(up_sess.direct_s3_multipart);
        let enc = up_sess
            .encryption
            .expect("per-file S3 encryption key issued");

        // Client encrypts bytes using PrismCrypt v1 and uploads directly to MinIO via presigned part URL!
        let key_arr: [u8; 32] = STANDARD
            .decode(&enc.file_key_b64)
            .unwrap()
            .try_into()
            .unwrap();
        let salt_arr: [u8; 32] = STANDARD
            .decode(&enc.file_salt_b64)
            .unwrap()
            .try_into()
            .unwrap();
        let fk = PrismCryptFileKey::from_parts(key_arr, salt_arr, enc.chunk_size_bytes).unwrap();
        let ciphertext = encrypt_all(&fk, &mp4_bytes).unwrap();

        let presign: PresignUploadPartResponse = http
            .get(format!(
                "{base}/api/v1/uploads/{}/parts/1/presign",
                up_sess.upload_id
            ))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();

        let put_resp = http
            .put(&presign.url)
            .body(ciphertext)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let etag = put_resp
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .trim_matches('"')
            .to_string();

        let completed: serde_json::Value = http
            .post(format!(
                "{base}/api/v1/uploads/{}/complete",
                up_sess.upload_id
            ))
            .bearer_auth(&admin.access_token)
            .json(&CompleteUploadRequest {
                parts: Some(vec![CompleteUploadPartDto {
                    part_number: 1,
                    etag,
                }]),
                expected_blake3: None,
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();

        let uploaded_item_id = completed["item_ids"][0].as_str().unwrap();
        let uploaded_detail: MediaItemDetailDto = http
            .get(format!("{base}/api/v1/items/{uploaded_item_id}"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(uploaded_detail.summary.title, "Night of the Living Dead");
        assert!(uploaded_detail.files[0].is_encrypted_s3);

        // Verify worker-decrypted stream matches original MP4 byte-for-byte!
        let streamed = http
            .get(format!(
                "{base}/api/v1/stream/{}",
                uploaded_detail.files[0].id
            ))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(&streamed[..], &mp4_bytes[..]);
    }

    handle.shutdown().await;
    tmdb_task.abort();
}
