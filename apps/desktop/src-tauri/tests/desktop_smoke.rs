use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prism_core::{CipherSuite, RelPath};
use prism_crypto::{PRISM_CRYPT_DEFAULT_CHUNK_SIZE, PrismCryptFileKey, encrypt_all};
use prism_desktop_lib::daemon::DesktopWorkerDaemon;
use prism_desktop_lib::loopback_decrypt::LoopbackDecryptorServer;
use prism_protocol::{S3DecryptionParamsDto, ServerInfoResponse};
use prism_storage::{PresignHeaders, S3Config, S3Credentials, S3Driver, StorageDriver};
use uuid::Uuid;

#[tokio::test]
async fn desktop_worker_daemon_lifecycle_and_clean_postgres_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let worker_dir = tmp.path().join("worker");

    let daemon = DesktopWorkerDaemon::start(worker_dir.clone(), "127.0.0.1:0".parse().unwrap())
        .await
        .expect("desktop worker daemon should start cleanly");
    let base_url = daemon.worker_url();

    // Verify embedded Postgres + Axum API are healthy
    let http = reqwest::Client::new();
    let info: ServerInfoResponse = http
        .get(format!("{base_url}/api/v1/info"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info.display_name, "Prism Desktop Worker");
    assert!(!info.initialized);

    // Job counts for the tray, and a rescan of zero sources.
    let jobs = daemon.job_summary().await.expect("job summary");
    assert_eq!(
        (jobs.running, jobs.cloud_waiting, jobs.failed_last_hour),
        (0, 0, 0)
    );
    assert_eq!(daemon.rescan_all_sources().await.unwrap(), 0);

    // Pause / resume jobs toggle (the worker's job loops honour it)
    assert!(!daemon.is_jobs_paused());
    assert!(daemon.set_jobs_paused(true));
    assert!(daemon.is_jobs_paused());
    assert!(!daemon.set_jobs_paused(false));
    assert!(!daemon.is_jobs_paused());
    daemon.set_jobs_paused(true);

    // Shutdown cleanly and confirm postmaster.pid is gone (zero orphan embedded postgres!)
    daemon.shutdown().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !worker_dir.join("pgdata").join("postmaster.pid").exists(),
        "embedded postgres must shut down cleanly leaving no postmaster.pid"
    );
}

#[tokio::test]
async fn loopback_s3_aes256gcm_range_decryptor_and_offline_cache() {
    let cache_dir = tempfile::tempdir().unwrap();
    let loopback = LoopbackDecryptorServer::start(cache_dir.path().to_path_buf())
        .await
        .unwrap();

    // Generate 210 KiB synthetic movie payload spanning 4 PrismCrypt chunks (64 KiB each)
    let plaintext: Vec<u8> = (0..(210 * 1024))
        .map(|i| ((i * 73 + 19) % 251) as u8)
        .collect();
    let file_key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    let ciphertext = encrypt_all(&file_key, &plaintext).unwrap();
    let source_object_id = Uuid::now_v7();

    // If Docker MinIO is configured in env, test against REAL MinIO presigned GET URLs;
    // otherwise spin up an in-process RFC 9110 Range HTTP server serving the encrypted blob!
    let (presigned_url, _mock_server_guard) =
        if let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") {
            let bucket = std::env::var("PRISM_TEST_MINIO_BUCKET")
                .unwrap_or_else(|_| "prism-desktop-test".into());
            let driver = S3Driver::new(S3Config {
                endpoint_url: Some(endpoint),
                presign_public_endpoint_url: None,
                region: "us-east-1".into(),
                bucket,
                root_prefix: RelPath::parse("desktop-encrypted").unwrap(),
                path_style: true,
                credentials: S3Credentials {
                    access_key_id: std::env::var("PRISM_TEST_MINIO_ACCESS_KEY")
                        .unwrap_or_else(|_| "prismminio".into()),
                    secret_access_key: std::env::var("PRISM_TEST_MINIO_SECRET_KEY")
                        .unwrap_or_else(|_| "prismminiosecret".into()),
                },
            });
            driver.ensure_bucket().await.unwrap();
            let rel = RelPath::parse("sample.mp4.prismcrypt").unwrap();
            driver
                .put_bytes(&rel, bytes::Bytes::from(ciphertext.clone()))
                .await
                .unwrap();
            let expires_at = std::time::SystemTime::now() + Duration::from_secs(300);
            let url = driver
                .presign_get(&rel, expires_at.into(), PresignHeaders::default())
                .await
                .unwrap()
                .unwrap()
                .to_string();
            (url, None)
        } else {
            let ct = ciphertext.clone();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let router = axum::Router::new().route(
                "/obj",
                axum::routing::get(move |headers: axum::http::HeaderMap| {
                    let ct = ct.clone();
                    async move {
                        if let Some(r) = headers
                            .get(axum::http::header::RANGE)
                            .and_then(|v| v.to_str().ok())
                        {
                            let spec = r.trim_start_matches("bytes=");
                            let (s, e) = spec.split_once('-').unwrap();
                            let start: usize = s.parse().unwrap();
                            let end: usize = e.parse::<usize>().unwrap().min(ct.len() - 1);
                            let slice = ct[start..=end].to_vec();
                            axum::response::Response::builder()
                                .status(axum::http::StatusCode::PARTIAL_CONTENT)
                                .header(
                                    axum::http::header::CONTENT_RANGE,
                                    format!("bytes {start}-{end}/{}", ct.len()),
                                )
                                .body(axum::body::Body::from(slice))
                                .unwrap()
                        } else {
                            axum::response::Response::builder()
                                .status(axum::http::StatusCode::OK)
                                .body(axum::body::Body::from(ct))
                                .unwrap()
                        }
                    }
                }),
            );
            let handle = tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            });
            (format!("http://{addr}/obj"), Some(handle))
        };

    let decryption = S3DecryptionParamsDto {
        source_object_id,
        cipher_suite: CipherSuite::Aes256GcmV1,
        chunk_size_bytes: PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
        plaintext_size_bytes: plaintext.len() as u64,
        ciphertext_size_bytes: ciphertext.len() as u64,
        file_salt_b64: STANDARD.encode(file_key.salt),
        file_key_b64: STANDARD.encode(file_key.key),
    };

    let local_url = loopback
        .register_stream(
            presigned_url.clone(),
            decryption.clone(),
            "video/mp4".into(),
        )
        .await;
    let http = reqwest::Client::new();

    // 1. Full decrypted download via loopback HTTP
    let full = http
        .get(&local_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(full.as_ref(), plaintext.as_slice());

    // 2. Arbitrary cross-chunk & tail RFC 9110 Range seeks
    for (start, end) in [
        (0usize, 1023usize),
        (65_500, 65_600),
        (131_000, 200_000),
        (plaintext.len() - 500, plaintext.len() - 1),
    ] {
        let resp = http
            .get(&local_url)
            .header("Range", format!("bytes={start}-{end}"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
        let body = resp.bytes().await.unwrap();
        assert_eq!(body.as_ref(), &plaintext[start..=end]);
    }

    let sizes = loopback
        .offline_copy_sizes(vec![source_object_id])
        .await
        .unwrap();
    assert_eq!(sizes[&source_object_id], None);

    // 3. Offline download caches DECRYPTED plaintext on local device
    let cached_file = loopback
        .download_offline_decrypted(&presigned_url, &decryption)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&cached_file).unwrap(), plaintext);

    // A short copy can still satisfy a small range, but it isn't a complete download.
    std::fs::write(&cached_file, [0u8; 1024]).unwrap();
    let sizes = loopback
        .offline_copy_sizes(vec![source_object_id])
        .await
        .unwrap();
    assert_eq!(sizes[&source_object_id], Some(1024));
    let first = http
        .get(&local_url)
        .header("Range", "bytes=0-31")
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(first.bytes().await.unwrap().as_ref(), &plaintext[..32]);
    loopback
        .download_offline_decrypted(&presigned_url, &decryption)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&cached_file).unwrap(), plaintext);

    let sizes = loopback
        .offline_copy_sizes(vec![source_object_id])
        .await
        .unwrap();
    assert_eq!(sizes[&source_object_id], Some(plaintext.len() as u64));
    let mut stale = decryption.clone();
    stale.plaintext_size_bytes += 1;
    assert!(
        loopback
            .download_offline_decrypted(&presigned_url, &stale)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&cached_file).unwrap(), plaintext);

    // 4. Even if presigned URL expires/is dead, loopback serves from local decrypted offline cache!
    let offline_url = loopback
        .register_stream(
            "http://127.0.0.1:1/expired-presigned-url".into(),
            decryption,
            "video/mp4".into(),
        )
        .await;
    let cached_resp = http
        .get(&offline_url)
        .header("Range", "bytes=65500-65600")
        .send()
        .await
        .unwrap();
    assert_eq!(cached_resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        cached_resp.bytes().await.unwrap().as_ref(),
        &plaintext[65_500..=65_600]
    );

    loopback.shutdown().await;
}
