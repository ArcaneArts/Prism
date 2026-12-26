mod common;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use prism_core::{AccessMode, ContentType, DeliveryMode, DriverKind, WorkerRuntimeConfig};
use prism_crypto::{decrypt_all, encrypt_all, PrismCryptFileKey};
use prism_protocol::{
    AuthResponse, BootstrapRequest, ClientCapabilitiesDto, CompleteUploadPartDto,
    CompleteUploadRequest, CreateLibraryRequest, CreatePlaybackSessionRequest, CreateSourceRequest,
    CreateStorageConnectionRequest, CreateUploadRequest, LibraryDto, LibrarySourceAttachmentDto,
    MediaItemDetailDto, PendingObjectDto, PlaybackSessionResponse, PresignUploadPartResponse,
    SourceDto, StorageConnectionDto, UploadSessionResponse,
};
use prism_worker_lib::PrismWorkerHandle;

#[tokio::test]
async fn playback_decision_hls_remux_transcode_and_direct_encrypted_s3() {
    let data_dir = tempfile::tempdir().unwrap();
    let media_dir = tempfile::tempdir().unwrap();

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
        display_name: "Cycle6 Transcode Worker".into(),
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

    // Check HW accel detection endpoint
    let hw: serde_json::Value = http
        .get(format!("{base}/api/v1/admin/system/hwaccel"))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(hw["backends"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b == "software"));

    // Create local source & library
    let local_src: SourceDto = http
        .post(format!("{base}/api/v1/admin/sources"))
        .bearer_auth(&admin.access_token)
        .json(&CreateSourceRequest {
            name: "Local Media".into(),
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
            name: "Watch".into(),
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

    let mut pending: Vec<PendingObjectDto>;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        pending = http
            .get(format!("{base}/api/v1/pending"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if pending.iter().any(|p| p.filename.ends_with(".mkv")) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }

    let mkv_item_id = pending
        .iter()
        .find(|p| p.filename.ends_with(".mkv"))
        .unwrap()
        .item_id
        .unwrap();

    loop {
        let detail: MediaItemDetailDto = http
            .get(format!("{base}/api/v1/items/{mkv_item_id}"))
            .bearer_auth(&admin.access_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let video = detail
            .files
            .iter()
            .find(|file| file.filename.ends_with(".mkv"))
            .expect("the first Pending response must point to a real file");
        if video.video_codec.as_deref() == Some("h264")
            && video.audio_codec.as_deref() == Some("aac")
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "missing probe data: {video:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // 1. Request playback on MKV with web capabilities (mp4/webm only) -> MUST trigger WorkerHls Remux!
    let hls_session: PlaybackSessionResponse = http
        .post(format!("{base}/api/v1/playback/session"))
        .bearer_auth(&admin.access_token)
        .json(&CreatePlaybackSessionRequest {
            item_id: mkv_item_id,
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
                audio_codecs: vec!["aac".into()],
                containers: vec!["mp4".into()],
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
    assert_eq!(hls_session.delivery, DeliveryMode::WorkerHls);
    assert!(
        hls_session.decision_reason.contains("remux"),
        "{}",
        hls_session.decision_reason
    );
    assert!(hls_session.stream_url.ends_with("/index.m3u8"));

    let m3u8 = http
        .get(format!("{base}{}", hls_session.stream_url))
        .bearer_auth(&admin.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(m3u8.contains("#EXTM3U"));
    assert!(m3u8.contains("init.mp4"));

    let init_bytes = http
        .get(format!(
            "{base}/api/v1/transcode/{}/init.mp4",
            hls_session.session_id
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
    assert!(!init_bytes.is_empty());

    // Stop transcode session and assert temp directory was reaped!
    http.delete(format!(
        "{base}/api/v1/transcode/{}",
        hls_session.session_id
    ))
    .bearer_auth(&admin.access_token)
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap();
    assert!(!data_dir
        .path()
        .join("transcode")
        .join(hls_session.session_id.to_string())
        .exists());

    // 2. Direct Encrypted S3 Playback against Docker MinIO (proving 0 media bytes proxied through Worker!)
    if let Ok(minio_ep) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") {
        let minio_access =
            std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
        let minio_secret =
            std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
        let bucket = format!("prism-play-{}", prism_core::new_id());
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
                name: "MinIO Play".into(),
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
                name: "Encrypted S3 Watch".into(),
                driver_kind: DriverKind::S3,
                storage_connection_id: Some(conn.id),
                encrypt_s3: Some(true),
                s3_filename_mode: None,
                root_path_or_prefix: "watch".into(),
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
                relative_path: "Big.Buck.Bunny.2008.mp4".into(),
                plaintext_size_bytes: mp4_bytes.len() as u64,
                chunk_size_bytes: None,
                conflict_policy: None,
                pre_identified: None,
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let up_enc = up_sess.encryption.unwrap();
        let fk = PrismCryptFileKey::from_parts(
            STANDARD
                .decode(&up_enc.file_key_b64)
                .unwrap()
                .try_into()
                .unwrap(),
            STANDARD
                .decode(&up_enc.file_salt_b64)
                .unwrap()
                .try_into()
                .unwrap(),
            up_enc.chunk_size_bytes,
        )
        .unwrap();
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
        let s3_item_id: uuid::Uuid = completed["item_ids"][0].as_str().unwrap().parse().unwrap();

        // Request playback session -> MUST return DeliveryMode::S3Direct with direct MinIO presigned URL + per-file key!
        let s3_play: PlaybackSessionResponse = http
            .post(format!("{base}/api/v1/playback/session"))
            .bearer_auth(&admin.access_token)
            .json(&CreatePlaybackSessionRequest {
                item_id: s3_item_id,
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
                    audio_codecs: vec!["aac".into()],
                    containers: vec!["mp4".into()],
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

        assert_eq!(s3_play.delivery, DeliveryMode::S3Direct);
        assert_eq!(s3_play.content_type.as_deref(), Some("video/mp4"));
        assert!(
            s3_play.stream_url.starts_with(&minio_ep),
            "expected direct MinIO URL, got {}",
            s3_play.stream_url
        );
        let dec_params = s3_play
            .decryption
            .expect("per-file decryption key returned");

        // Fetch encrypted blob DIRECTLY from MinIO (0 media bytes through Worker!) and decrypt client-side!
        let direct_ct = http
            .get(&s3_play.stream_url)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(&direct_ct[0..8], b"PRSMENC1");

        let client_fk = PrismCryptFileKey::from_parts(
            STANDARD
                .decode(&dec_params.file_key_b64)
                .unwrap()
                .try_into()
                .unwrap(),
            STANDARD
                .decode(&dec_params.file_salt_b64)
                .unwrap()
                .try_into()
                .unwrap(),
            dec_params.chunk_size_bytes,
        )
        .unwrap();
        let client_plain = decrypt_all(&client_fk, &direct_ct).unwrap();
        assert_eq!(client_plain, mp4_bytes);
    }

    handle.shutdown().await;
}
