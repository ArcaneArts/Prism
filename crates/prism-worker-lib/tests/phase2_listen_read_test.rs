use std::path::PathBuf;
use std::process::Command;

use axum::routing::get;
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use prism_core::{
    AccessMode, ContentType, DeliveryMode, DriverKind, ItemKind, S3FilenameMode,
    WorkerRuntimeConfig,
};
use prism_crypto::{
    decrypt_all, decrypt_chunk, encrypt_all, map_plaintext_range_to_ciphertext, PrismCryptFileKey,
};
use prism_protocol::{
    AuthResponse, BootstrapRequest, ClientCapabilitiesDto, CompleteUploadPartDto,
    CompleteUploadRequest, CreateLibraryRequest, CreatePlaybackSessionRequest, CreateSourceRequest,
    CreateStorageConnectionRequest, CreateUploadRequest, EbookLocatorDto, IdentifyCandidateDto,
    IdentifyItemRequest, IdentifyProbeRequest, IdentifyProbeResponse, LibraryDto,
    LibrarySourceAttachmentDto, ListenHomeResponse, MediaItemDetailDto, PlaybackSessionResponse,
    PresignUploadPartResponse, ProgressDto, ReadHomeResponse, SourceDto, StorageConnectionDto,
    UpdateProgressRequest, UploadSessionResponse, WatchHomeResponse,
};
use prism_worker_lib::PrismWorkerHandle;

#[tokio::test]
async fn phase2_six_type_scan_listen_read_podcasts_and_direct_encrypted_s3() {
    let media_dir = tempfile::tempdir().unwrap();
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/generate_fixtures.sh");
    let status = Command::new("bash")
        .arg(&script)
        .arg(media_dir.path())
        .status()
        .expect("run generate_fixtures.sh");
    assert!(status.success());

    // Record original sizes/paths of multi-file audiobook & ebooks to assert zero file moving!
    let ab_part1 = media_dir
        .path()
        .join("Audiobooks/The Time Machine/01 - Chapter 1.mp3");
    let ab_part2 = media_dir
        .path()
        .join("Audiobooks/The Time Machine/02 - Chapter 2.mp3");
    let epub_path = media_dir.path().join("Books/A Tale of Prism.epub");
    let pdf_path = media_dir.path().join("Books/Sample Guide.pdf");
    let flac_path = media_dir
        .path()
        .join("Music/Public Domain/02 - Moonlight Sonata.flac");
    assert!(ab_part1.exists() && ab_part2.exists() && epub_path.exists() && pdf_path.exists());

    // Start deterministic mock MusicBrainz + OpenLibrary server
    let mock_router = Router::new()
        .route(
            "/ws/2/release",
            get(|| async {
                Json(serde_json::json!({
                    "releases": [{
                        "id": "mb-rel-piano",
                        "title": "Piano Sonatas",
                        "date": "1801-01-01",
                        "score": 96,
                        "artist-credit": [{"name": "Ludwig van Beethoven"}]
                    }]
                }))
            }),
        )
        .route(
            "/ws/2/recording",
            get(|| async {
                Json(serde_json::json!({
                    "recordings": [{
                        "id": "mb-rec-moonlight",
                        "title": "Moonlight Sonata",
                        "score": 95,
                        "artist-credit": [{"name": "Ludwig van Beethoven"}],
                        "releases": [{"id": "mb-rel-piano", "date": "1801-01-01"}]
                    }]
                }))
            }),
        )
        .route(
            "/search.json",
            get(|| async {
                Json(serde_json::json!({
                    "docs": [{
                        "key": "/works/OL999W",
                        "title": "A Tale of Prism",
                        "author_name": ["Ada Lovelace"],
                        "first_publish_year": 2025,
                        "cover_i": 12345
                    }]
                }))
            }),
        );
    let mock_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_router).await;
    });
    let mock_base = format!("http://{mock_addr}");

    let data_dir = tempfile::tempdir().unwrap();
    let worker = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Phase 2 Test Worker".into(),
            musicbrainz_api_base_url: Some(format!("{mock_base}/ws/2")),
            coverart_api_base_url: Some(mock_base.clone()),
            openlibrary_api_base_url: Some(mock_base.clone()),
            audnexus_api_base_url: Some(mock_base.clone()),
            audible_api_base_url: Some(mock_base.clone()),
            lrclib_api_base_url: Some(mock_base.clone()),
            deezer_api_base_url: Some("http://127.0.0.1:9".into()),
            itunes_api_base_url: Some("http://127.0.0.1:9".into()),
            tvmaze_api_base_url: Some("http://127.0.0.1:9".into()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    let base = format!("http://{}", worker.local_addr);
    let http = reqwest::Client::new();

    // 1. Bootstrap admin + attach mixed local source containing ALL 6 content types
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

    let local_src: SourceDto = http
        .post(format!("{base}/api/v1/admin/sources"))
        .bearer_auth(&admin.access_token)
        .json(&CreateSourceRequest {
            name: "All Media Local".into(),
            driver_kind: DriverKind::LocalFs,
            storage_connection_id: None,
            encrypt_s3: Some(false),
            s3_filename_mode: Some(S3FilenameMode::Plaintext),
            root_path_or_prefix: media_dir.path().to_string_lossy().to_string(),
            access_mode: AccessMode::ReadOnly,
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
            default_upload_source_id: None,
            default_upload_subpath: None,
            sources: vec![LibrarySourceAttachmentDto {
                source_id: local_src.id,
                priority: 0,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: false,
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

    http.post(format!("{base}/api/v1/admin/sources/{}/scan", local_src.id))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // 2. Wait for background worker to scan Music, Audiobooks, Video & Audio Podcasts, EPUB & PDF!
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
    let (listen_home, read_home, watch_home) = loop {
        let lh: ListenHomeResponse = http
            .get(format!("{base}/api/v1/listen/home"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let rh: ReadHomeResponse = http
            .get(format!("{base}/api/v1/read/home"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let wh: WatchHomeResponse = http
            .get(format!("{base}/api/v1/watch/home"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();

        if !lh.recent_albums.is_empty()
            && lh.recent_tracks.len() >= 2
            && lh.recent_audiobooks.len() >= 2
            && !lh.recent_audio_podcasts.is_empty()
            && !rh.recent_epubs.is_empty()
            && !rh.recent_pdfs.is_empty()
            && !wh.recent_video_podcasts.is_empty()
        {
            break (lh, rh, wh);
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Phase 2 background scanners did not populate all tabs in time:\nlisten={lh:?}\nread={rh:?}\nwatch_vpods={:?}",
            wh.recent_video_podcasts
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };

    // Verify Music track detail (FLAC w/ ReplayGain + .lrc synced lyrics + folder cover!)
    let moonlight = listen_home
        .recent_tracks
        .iter()
        .find(|t| t.title == "Moonlight Sonata")
        .expect("FLAC Moonlight Sonata track");
    assert!(moonlight.poster_artifact_id.is_some());
    let moonlight_detail: MediaItemDetailDto = http
        .get(format!("{base}/api/v1/items/{}", moonlight.id))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tm = moonlight_detail.track_meta.expect("track_meta populated");
    assert!(tm.replaygain_track_db.is_some());
    assert!(tm
        .lyrics_lrc
        .as_deref()
        .unwrap_or("")
        .contains("Adagio sostenuto"));

    // Verify Multi-file Folder Audiobook merged into 1 item with 2 virtual chapters & untouched files!
    let time_machine = listen_home
        .recent_audiobooks
        .iter()
        .find(|a| a.title == "The Time Machine")
        .expect("merged folder audiobook");
    let ab_detail: MediaItemDetailDto = http
        .get(format!("{base}/api/v1/items/{}", time_machine.id))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        ab_detail.chapters.len(),
        2,
        "multi-file audiobook must have 2 virtual chapters"
    );
    assert_eq!(
        ab_detail.files.len(),
        2,
        "multi-file audiobook must attach both files"
    );
    assert_eq!(
        ab_detail.audiobook_meta.as_ref().unwrap().author.as_deref(),
        Some("H. G. Wells")
    );
    assert!(ab_part1.exists() && ab_part2.exists(), "zero files moved!");

    // Each part plays in its own session (chapter by chapter); with no file named, part 1.
    let audio_caps = ClientCapabilitiesDto {
        requires_sdr: false,
        supports_audio_track_selection: false,
        video_codecs: vec![],
        audio_codecs: vec!["mp3".into(), "aac".into()],
        containers: vec!["mp3".into()],
        supports_s3_direct_decrypt: true,
        max_audio_channels: None,
        max_bitrate_bps: None,
    };
    let part_session = |media_file_id: Option<uuid::Uuid>| {
        http.post(format!("{base}/api/v1/playback/session"))
            .bearer_auth(&admin.access_token)
            .json(&CreatePlaybackSessionRequest {
                item_id: time_machine.id,
                media_file_id,
                start_position_ms: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
                retry_capped_video: false,
                retry_video_decode: false,
                capabilities: audio_caps.clone(),
            })
            .send()
    };
    let mut part_files: Vec<_> = ab_detail
        .chapters
        .iter()
        .filter_map(|c| c.media_file_id)
        .collect();
    part_files.dedup();
    assert_eq!(part_files.len(), 2, "one file per chapter");
    for fid in &part_files {
        let sess: PlaybackSessionResponse = part_session(Some(*fid))
            .await
            .unwrap()
            .error_for_status()
            .expect("audiobook part must be playable")
            .json()
            .await
            .unwrap();
        assert_eq!(sess.media_file_id, *fid);
        let bytes = http
            .get(format!("{base}{}", sess.stream_url))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert!(bytes.len() > 1000, "part streams its audio");
    }
    let first: PlaybackSessionResponse = part_session(None)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        first.media_file_id, part_files[0],
        "default session starts at part 1"
    );

    // Verify Video Podcast routed to Watch, Audio Podcast routed to Listen
    assert!(watch_home
        .recent_video_podcasts
        .iter()
        .any(|p| p.is_video_podcast == Some(true)));
    assert!(listen_home
        .recent_audio_podcasts
        .iter()
        .any(|p| p.is_video_podcast == Some(false)));

    // Verify EPUB 3 (extracted cover + 2 TOC chapters + has_drm=false) & 3-page PDF (page_count=3)
    let epub_item = &read_home.recent_epubs[0];
    assert_eq!(epub_item.title, "A Tale of Prism");
    assert!(epub_item.poster_artifact_id.is_some());
    let epub_detail: MediaItemDetailDto = http
        .get(format!("{base}/api/v1/items/{}", epub_item.id))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let em = epub_detail.ebook_meta.expect("ebook_meta");
    assert_eq!(em.format, "epub");
    assert_eq!(em.author.as_deref(), Some("Ada Lovelace"));
    assert!(!em.has_drm);
    assert_eq!(em.toc.len(), 2);

    let pdf_item = &read_home.recent_pdfs[0];
    let pdf_detail: MediaItemDetailDto = http
        .get(format!("{base}/api/v1/items/{}", pdf_item.id))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pdf_detail.ebook_meta.as_ref().unwrap().format, "pdf");
    assert_eq!(pdf_detail.ebook_meta.as_ref().unwrap().page_count, Some(3));

    // Verify reading progress with CFI/page locator moves book into Currently Reading!
    let prog: ProgressDto = http
        .put(format!("{base}/api/v1/progress/{}", epub_item.id))
        .bearer_auth(&admin.access_token)
        .json(&UpdateProgressRequest {
            expected_profile_key: None,
            position_ms: 0,
            percent_complete: 0.45,
            playback_rate: Some(1.0),
            completed: Some(false),
            selected_audio_stream: None,
            selected_subtitle_stream: None,
            ebook_locator: Some(EbookLocatorDto {
                cfi: Some("epubcfi(/6/4!/4/2)".into()),
                page_number: Some(12),
                total_pages: Some(30),
                scroll_pct: Some(0.45),
            }),
            client_updated_at: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        prog.ebook_locator.as_ref().and_then(|l| l.cfi.as_deref()),
        Some("epubcfi(/6/4!/4/2)")
    );
    let read_after: ReadHomeResponse = http
        .get(format!("{base}/api/v1/read/home"))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(read_after.currently_reading.len(), 1);

    // 3. Unified 6-type /identify/probe & /identify/search (MusicBrainz + OpenLibrary + Podcast)
    let probe_music: IdentifyProbeResponse = http
        .post(format!("{base}/api/v1/identify/probe"))
        .bearer_auth(&admin.access_token)
        .json(&IdentifyProbeRequest {
            filename: "02 - Moonlight Sonata.flac".into(),
            relative_path: Some("Music/02 - Moonlight Sonata.flac".into()),
            size_bytes: Some(12345),
            opensubtitles_hash: None,
            hint_kind: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        probe_music.confident_match.as_ref().unwrap().provider,
        "musicbrainz"
    );

    for (filename, matched, count) in [
        ("Scan 2025-02-18 13.15.09.pdf", false, 0),
        ("E-book (12).epub", false, 0),
        ("A Tale of Prism.cbz", false, 0),
        ("A Tale of Prism.epub", true, 1),
        ("A Tale of Prism by Ada Lovelace.epub", true, 1),
        ("A Tale of Prism by Grace Hopper.pdf", false, 1),
        ("An Unrelated Story.epub", false, 1),
    ] {
        let probe: IdentifyProbeResponse = http
            .post(format!("{base}/api/v1/identify/probe"))
            .bearer_auth(&admin.access_token)
            .json(&serde_json::json!({ "filename": filename }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(probe.confident_match.is_some(), matched, "{filename}");
        assert_eq!(probe.candidates.len(), count, "{filename}");
    }

    let search_books: Vec<IdentifyCandidateDto> = http
        .get(format!("{base}/api/v1/identify/search?kind=ebook&q=Prism"))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(search_books[0].provider, "openlibrary");
    assert_eq!(search_books[0].item_kind, ItemKind::Ebook);

    // 4. Optional Docker MinIO Direct Encrypted S3 check for FLAC, EPUB 3, and progressive byte-range PDF!
    if let Ok(minio_ep) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") {
        let minio_access =
            std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
        let minio_secret =
            std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
        let bucket = format!("prism-p2-{}", prism_core::new_id());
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
                name: "MinIO P2".into(),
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
                name: "Encrypted S3 Mixed".into(),
                driver_kind: DriverKind::S3,
                storage_connection_id: Some(conn.id),
                encrypt_s3: Some(true),
                s3_filename_mode: Some(S3FilenameMode::ObjectId),
                root_path_or_prefix: "mixed".into(),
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

        let s3_lib: LibraryDto = http
            .post(format!("{base}/api/v1/admin/libraries"))
            .bearer_auth(&admin.access_token)
            .json(&CreateLibraryRequest {
                name: "Cloud Mixed".into(),
                content_type: ContentType::Mixed,
                description: None,
                default_upload_source_id: Some(s3_src.id),
                default_upload_subpath: None,
                sources: vec![LibrarySourceAttachmentDto {
                    source_id: s3_src.id,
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

        for (file_path, rel_name, kind, title) in [
            (
                &flac_path,
                "Moonlight.flac",
                ItemKind::Track,
                "Moonlight Sonata",
            ),
            (&epub_path, "Prism.epub", ItemKind::Ebook, "A Tale of Prism"),
            (
                &pdf_path,
                "Sample.pdf",
                ItemKind::Ebook,
                "Prism Sample Guide",
            ),
        ] {
            let plaintext = std::fs::read(file_path).unwrap();
            let up: UploadSessionResponse = http
                .post(format!("{base}/api/v1/uploads"))
                .bearer_auth(&admin.access_token)
                .json(&CreateUploadRequest {
                    upload_id: None,
                    target_library_id: Some(s3_lib.id),
                    target_source_id: s3_src.id,
                    relative_path: rel_name.into(),
                    plaintext_size_bytes: plaintext.len() as u64,
                    chunk_size_bytes: None,
                    conflict_policy: None,
                    pre_identified: Some(IdentifyItemRequest {
                        provider: "manual".into(),
                        external_id: rel_name.into(),
                        item_kind: kind,
                        title: Some(title.into()),
                        year: Some(2025),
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
            assert!(up.direct_s3_multipart);
            let enc = up.encryption.expect("per-file AES-256-GCM params");
            let key: [u8; 32] = STANDARD
                .decode(&enc.file_key_b64)
                .unwrap()
                .try_into()
                .unwrap();
            let salt: [u8; 32] = STANDARD
                .decode(&enc.file_salt_b64)
                .unwrap()
                .try_into()
                .unwrap();
            let fk = PrismCryptFileKey::from_parts(key, salt, enc.chunk_size_bytes).unwrap();
            let ciphertext = encrypt_all(&fk, &plaintext).unwrap();

            let presigned: PresignUploadPartResponse = http
                .get(format!(
                    "{base}/api/v1/uploads/{}/parts/1/presign",
                    up.upload_id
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
                .put(&presigned.url)
                .body(ciphertext.clone())
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let etag = put_resp.headers()["etag"].to_str().unwrap().to_string();

            let completed: serde_json::Value = http
                .post(format!("{base}/api/v1/uploads/{}/complete", up.upload_id))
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
            let item_id: uuid::Uuid =
                serde_json::from_value(completed["item_ids"][0].clone()).unwrap();

            let sess: PlaybackSessionResponse = http
                .post(format!("{base}/api/v1/playback/session"))
                .bearer_auth(&admin.access_token)
                .json(&CreatePlaybackSessionRequest {
                    item_id,
                    media_file_id: None,
                    start_position_ms: None,
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                    retry_capped_video: false,
                    retry_video_decode: false,
                    capabilities: ClientCapabilitiesDto {
                        requires_sdr: false,
                        supports_audio_track_selection: false,
                        video_codecs: vec!["h264".into()],
                        audio_codecs: vec![
                            "flac".into(),
                            "aac".into(),
                            "mp3".into(),
                            "opus".into(),
                        ],
                        containers: vec![
                            "mp4".into(),
                            "flac".into(),
                            "mp3".into(),
                            "epub".into(),
                            "pdf".into(),
                        ],
                        supports_s3_direct_decrypt: true,
                        max_audio_channels: None,
                        max_bitrate_bps: None,
                    },
                })
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();

            assert_eq!(sess.delivery, DeliveryMode::S3Direct);
            assert!(
                sess.stream_url.starts_with(&minio_ep),
                "expected direct MinIO URL for {rel_name}, got {}",
                sess.stream_url
            );
            let dec = sess.decryption.expect("decryption params");

            // Fetch directly from MinIO (0 media bytes through Worker!) and decrypt bit-exact
            let direct_bytes = http
                .get(&sess.stream_url)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .bytes()
                .await
                .unwrap();
            let decrypted = decrypt_all(&fk, &direct_bytes).unwrap();
            assert_eq!(
                decrypted, plaintext,
                "direct MinIO AES-256-GCM decrypt mismatch for {rel_name}"
            );

            // For PDF: also prove progressive byte-range decryption directly from MinIO!
            if rel_name.ends_with(".pdf") {
                let plan = map_plaintext_range_to_ciphertext(
                    0..64,
                    dec.chunk_size_bytes,
                    dec.ciphertext_size_bytes,
                )
                .unwrap();
                let range_bytes = http
                    .get(&sess.stream_url)
                    .header(
                        "Range",
                        format!(
                            "bytes={}-{}",
                            plan.ciphertext_range.start,
                            plan.ciphertext_range.end - 1
                        ),
                    )
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .bytes()
                    .await
                    .unwrap();
                let hdr = fk.header();
                let chunk_pt = decrypt_chunk(
                    &fk,
                    &hdr,
                    plan.first_chunk,
                    plan.first_chunk + 1 == plan.total_chunks,
                    &range_bytes,
                )
                .unwrap();
                assert_eq!(&chunk_pt[0..64], &plaintext[0..64]);
            }
        }
    }

    let _ = lib;
    mock_task.abort();
    worker.shutdown().await;
}
