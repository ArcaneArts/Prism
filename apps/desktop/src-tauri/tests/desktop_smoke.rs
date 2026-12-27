use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prism_core::{CipherSuite, RelPath};
use prism_crypto::{PRISM_CRYPT_DEFAULT_CHUNK_SIZE, PrismCryptFileKey, encrypt_all};
use prism_desktop_lib::daemon::DesktopWorkerDaemon;
use prism_desktop_lib::loopback_decrypt::{LoopbackDecryptorServer, OfflineDownload};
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
    loopback.unregister_stream(&local_url).await;
    let closed = http.get(&local_url).send().await.unwrap();
    assert_eq!(closed.status(), reqwest::StatusCode::NOT_FOUND);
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
    assert_eq!(cached_resp.headers()["cache-control"], "no-store");
    assert_eq!(
        cached_resp.bytes().await.unwrap().as_ref(),
        &plaintext[65_500..=65_600]
    );

    loopback.shutdown().await;
}

#[tokio::test]
async fn desktop_download_streams_privately_and_keeps_the_previous_copy_on_failure() {
    use prism_crypto::{PRISM_CRYPT_HEADER_LEN, PRISM_CRYPT_TAG_LEN};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::time::{sleep, timeout};

    // The parent kills this copy of the test before any destructors can run.
    const CHILD: &str = "PRISM_TEST_INTERRUPTED_DOWNLOAD";
    if std::env::var_os(CHILD).is_some() {
        let (dir, url, params): (std::path::PathBuf, String, S3DecryptionParamsDto) =
            serde_json::from_reader(std::io::stdin()).unwrap();
        let server = LoopbackDecryptorServer::start(dir).await.unwrap();
        server
            .download_offline_decrypted(&url, &params)
            .await
            .unwrap();
        panic!("interrupted download finished");
    }

    let dir = tempfile::tempdir().unwrap();
    let server = LoopbackDecryptorServer::start(dir.path().to_owned())
        .await
        .unwrap();
    let key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    let chunk = key.chunk_size as usize;
    let data = vec![42; chunk * 4 + 3];
    let encrypted = encrypt_all(&key, &data).unwrap();
    let id = Uuid::now_v7();
    let target = server.offline_cache_path(id);
    let params = S3DecryptionParamsDto {
        source_object_id: id,
        cipher_suite: CipherSuite::Aes256GcmV1,
        chunk_size_bytes: key.chunk_size,
        plaintext_size_bytes: data.len() as u64,
        ciphertext_size_bytes: encrypted.len() as u64,
        file_salt_b64: STANDARD.encode(key.salt),
        file_key_b64: STANDARD.encode(key.key),
    };
    std::fs::write(&target, b"previous").unwrap();
    let split = PRISM_CRYPT_HEADER_LEN + chunk + PRISM_CRYPT_TAG_LEN;
    for reason in [
        "kill", "cancel", "sign out", "late", "damaged", "short", "extra", "ok",
    ] {
        let mut payload = encrypted.clone();
        match reason {
            "damaged" => *payload.last_mut().unwrap() ^= 1,
            "short" => payload.truncate(payload.len() - 1),
            "extra" => payload.push(0),
            _ => {}
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/object?sig=private-example",
            listener.local_addr().unwrap()
        );
        let (resume, release) = tokio::sync::oneshot::channel::<()>();
        let origin = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            let mut socket = reader.into_inner();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(&payload[..split]).await.unwrap();
            if release.await.is_ok() {
                let _ = socket.write_all(&payload[split..]).await;
            }
        });
        let partial = async {
            loop {
                for entry in std::fs::read_dir(dir.path()).unwrap() {
                    let path = entry.unwrap().path();
                    if path != target && path.metadata().unwrap().len() == chunk as u64 {
                        return path;
                    }
                }
                sleep(Duration::from_millis(10)).await;
            }
        };
        if reason == "kill" {
            let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "desktop_download_streams_privately_and_keeps_the_previous_copy_on_failure",
                ])
                .env(CHILD, "1")
                .stdin(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let args = serde_json::to_vec(&(dir.path(), &url, &params)).unwrap();
            child.stdin.take().unwrap().write_all(&args).await.unwrap();
            let path = timeout(Duration::from_secs(10), partial)
                .await
                .expect("child never wrote the first chunk");
            let reopen = async || {
                LoopbackDecryptorServer::start(dir.path().to_owned())
                    .await
                    .unwrap()
                    .shutdown()
                    .await
            };
            reopen().await;
            assert!(path.is_file(), "a second server removed a live download");
            child.kill().await.unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), &data[..chunk]);
            drop(resume);
            origin.await.unwrap();
            let unrelated = dir.path().join(".prism-download-foreign.part");
            std::fs::write(&unrelated, b"unrelated").unwrap();
            let folder = dir
                .path()
                .join(format!(".prism-download-{}.part", Uuid::now_v7()));
            std::fs::create_dir(&folder).unwrap();
            #[cfg(unix)]
            let link = dir
                .path()
                .join(format!(".prism-download-{}.part", Uuid::now_v7()));
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &link).unwrap();
            reopen().await;
            assert!(!path.exists(), "decrypted partial survived a restart");
            assert_eq!(std::fs::read(&target).unwrap(), b"previous");
            assert_eq!(std::fs::read(&unrelated).unwrap(), b"unrelated");
            std::fs::remove_file(unrelated).unwrap();
            std::fs::remove_dir(folder).unwrap();
            #[cfg(unix)]
            {
                assert!(link.is_symlink());
                std::fs::remove_file(link).unwrap();
            }
            continue;
        }
        let mut resources = tauri::ResourceTable::default();
        let id = resources.add(OfflineDownload::default());
        let mut save = Box::pin(server.stage_offline_download(
            &resources.get::<OfflineDownload>(id).unwrap(),
            &url,
            &params,
        ));
        tokio::select! {
            early = &mut save => panic!("finished before receiving the file: {early:?}"),
            path = timeout(Duration::from_secs(3), partial) => {
                let path = path.expect("first verified chunk was not written while the origin waited");
                // Windows holds a mandatory lock until publication. The kill case
                // above reads the exact same bytes after the process exits.
                #[cfg(not(windows))]
                assert_eq!(std::fs::read(&path).unwrap(), &data[..chunk]);
                #[cfg(unix)] {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
                }
                assert_eq!(std::fs::read(&target).unwrap(), b"previous");
            }
        }
        if reason == "cancel" {
            drop(save);
            drop(resume);
        } else if reason == "sign out" {
            drop(resources.take::<OfflineDownload>(id).unwrap());
            let result = timeout(Duration::from_secs(2), save)
                .await
                .expect("sign-out waited for the origin");
            assert!(result.unwrap_err().to_string().contains("cancelled"));
            drop(resume);
        } else {
            resume.send(()).unwrap();
            let result = save.await;
            let download = resources.take::<OfflineDownload>(id).unwrap();
            if reason == "ok" || reason == "late" {
                result.unwrap();
                assert_eq!(
                    std::fs::read(&target).unwrap(),
                    b"previous",
                    "published before confirmation"
                );
                if reason == "ok" {
                    assert_eq!(download.publish().unwrap(), target);
                } else {
                    drop(download);
                }
            } else {
                let message = result.unwrap_err().to_string();
                assert!(!message.contains("private-example"));
            }
        }
        origin.await.unwrap();
        let expected = if reason == "ok" {
            data.as_slice()
        } else {
            b"previous"
        };
        assert_eq!(std::fs::read(&target).unwrap(), expected);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    server.shutdown().await;
}

#[tokio::test]
async fn desktop_download_authenticates_empty_and_exact_chunk_files_and_redacts_http_errors() {
    let dir = tempfile::tempdir().unwrap();
    let server = LoopbackDecryptorServer::start(dir.path().to_owned())
        .await
        .unwrap();
    let key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    let mut params = S3DecryptionParamsDto {
        source_object_id: Uuid::now_v7(),
        cipher_suite: CipherSuite::Aes256GcmV1,
        chunk_size_bytes: key.chunk_size,
        plaintext_size_bytes: 0,
        ciphertext_size_bytes: 0,
        file_salt_b64: STANDARD.encode(key.salt),
        file_key_b64: STANDARD.encode(key.key),
    };
    let empty = encrypt_all(&key, &[]).unwrap();
    let mut broken = empty.clone();
    *broken.last_mut().unwrap() ^= 1;
    let data = vec![51; 128 * key.chunk_size as usize];
    let full = bytes::Bytes::from(encrypt_all(&key, &data).unwrap());
    let full_size = full.len();
    let empty_size = empty.len();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = axum::Router::new()
        .route("/empty", axum::routing::get(move || async move { empty }))
        .route("/broken", axum::routing::get(move || async move { broken }))
        .route("/full", axum::routing::get(move || async move { full }));
    let origin = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let url = |path: &str| format!("http://{addr}/{path}?signature=example-only");
    params.ciphertext_size_bytes = empty_size as u64;
    let message = server
        .download_offline_decrypted(&url("expired"), &params)
        .await
        .unwrap_err()
        .to_string();
    assert!(message.contains("404") && !message.contains("example-only"));
    assert!(
        server
            .download_offline_decrypted(&url("broken"), &params)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    let target = server
        .download_offline_decrypted(&url("empty"), &params)
        .await
        .unwrap();
    assert_eq!(target.metadata().unwrap().len(), 0);
    params.ciphertext_size_bytes = full_size as u64;
    params.plaintext_size_bytes = data.len() as u64;
    server
        .download_offline_decrypted(&url("full"), &params)
        .await
        .unwrap();
    assert_eq!(std::fs::read(target).unwrap(), data);
    origin.abort();
    let _ = origin.await;
    server.shutdown().await;
}

#[tokio::test]
async fn loopback_streams_open_ended_seeks_in_bounded_authenticated_windows() {
    use axum::{
        Router,
        body::Body,
        http::{HeaderMap, StatusCode, header},
        response::Response,
        routing::get,
    };
    use std::sync::{Arc, Mutex};

    let dir = tempfile::tempdir().unwrap();
    let server = LoopbackDecryptorServer::start(dir.path().to_owned())
        .await
        .unwrap();
    let chunk = PRISM_CRYPT_DEFAULT_CHUNK_SIZE as usize;
    let plain: Vec<u8> = (0..(35 * chunk + 93)).map(|i| (i % 251) as u8).collect();
    let key = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).unwrap();
    let data = bytes::Bytes::from(encrypt_all(&key, &plain).unwrap());
    let params = S3DecryptionParamsDto {
        source_object_id: Uuid::now_v7(),
        cipher_suite: CipherSuite::Aes256GcmV1,
        chunk_size_bytes: PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
        plaintext_size_bytes: plain.len() as u64,
        ciphertext_size_bytes: data.len() as u64,
        file_salt_b64: STANDARD.encode(key.salt),
        file_key_b64: STANDARD.encode(key.key),
    };
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let requests = ranges.clone();
    let resume = Arc::new(tokio::sync::Notify::new());
    let gate = resume.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/{mode}",
        get(
            move |axum::extract::Path(mode): axum::extract::Path<String>, headers: HeaderMap| {
                let data = data.clone();
                let requests = requests.clone();
                let gate = gate.clone();
                async move {
                    let (start, end) = headers[header::RANGE]
                        .to_str()
                        .unwrap()
                        .strip_prefix("bytes=")
                        .unwrap()
                        .split_once('-')
                        .unwrap();
                    let start = start.parse::<usize>().unwrap();
                    let end = end.parse::<usize>().unwrap();
                    if mode == "ignored" {
                        return Response::new(Body::from(data));
                    }
                    if mode == "denied" {
                        return Response::builder()
                            .status(StatusCode::FORBIDDEN)
                            .body(Body::empty())
                            .unwrap();
                    }
                    if mode == "stream" {
                        requests.lock().unwrap().push((start, end));
                        if start == 64 + 16 * (chunk + 16) {
                            gate.notified().await;
                        }
                    }
                    let last = if mode == "extra" { end + 1 } else { end };
                    Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{end}/{}", data.len()),
                        )
                        .body(Body::from(data.slice(start..=last)))
                        .unwrap()
                }
            },
        ),
    );
    let origin = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = server
        .register_stream(
            format!("http://{addr}/stream"),
            params.clone(),
            "video/mp4".into(),
        )
        .await;
    let mut reply = http
        .get(&url)
        .header("Range", "bytes=123-")
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(reply.content_length(), Some(plain.len() as u64 - 123));
    let first = reply.chunk().await.unwrap().unwrap();
    assert_eq!(first.as_ref(), &plain[123..123 + first.len()]);
    resume.notify_one();
    assert_eq!(
        reply.bytes().await.unwrap().as_ref(),
        &plain[123 + first.len()..]
    );
    let stride = chunk + 16;
    let second = 64 + 16 * stride;
    let third = 64 + 32 * stride;
    assert_eq!(
        *ranges.lock().unwrap(),
        [
            (64, second - 1),
            (second, third - 1),
            (third, params.ciphertext_size_bytes as usize - 1)
        ]
    );
    // A second read blocks on the middle window again. Revoking the URL must
    // wake it without the origin sending that window or finishing the movie.
    let mut pending = http.get(&url).send().await.unwrap();
    assert_eq!(pending.headers()[header::CACHE_CONTROL], "no-store");
    assert!(pending.chunk().await.unwrap().is_some());
    server.unregister_stream(&url).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(3), pending.bytes())
            .await
            .expect("revoked read still waiting on storage")
            .is_err()
    );
    resume.notify_one();
    assert_eq!(
        http.get(&url).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );

    for mode in ["ignored", "extra", "denied"] {
        let url = server
            .register_stream(
                format!("http://{addr}/{mode}?signature=private"),
                params.clone(),
                "video/mp4".into(),
            )
            .await;
        let reply = http
            .get(url)
            .header("Range", "bytes=0-31")
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::BAD_GATEWAY, "{mode}");
        assert!(!reply.text().await.unwrap().contains("private"));
    }
    origin.abort();
    server.shutdown().await;
}
