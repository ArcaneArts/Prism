//! Backup → restore → the restored worker still opens its encrypted S3 files.
//!
//! Needs MinIO (`PRISM_TEST_MINIO_ENDPOINT`, as the acceptance suites export); without it the
//! S3 half is skipped and the rest still runs against a local library.

use std::path::Path;
use std::process::Command;

use base64::{engine::general_purpose::STANDARD, Engine};
use prism_cli::{backup, inspect, keys, seal::KdfParams};
use prism_core::WorkerRuntimeConfig;
use prism_crypto::{decrypt_all, encrypt_all, PrismCryptFileKey};
use prism_worker_lib::PrismWorkerHandle;
use serde_json::{json, Value};

const PASS: &str = "correct horse battery staple";

fn config(data_dir: &Path) -> WorkerRuntimeConfig {
    let nowhere = Some("http://127.0.0.1:9".to_string());
    WorkerRuntimeConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        data_dir: data_dir.to_path_buf(),
        display_name: "Backup Test".into(),
        tmdb_api_base_url: nowhere.clone(),
        musicbrainz_api_base_url: nowhere.clone(),
        coverart_api_base_url: nowhere.clone(),
        openlibrary_api_base_url: nowhere.clone(),
        audnexus_api_base_url: nowhere.clone(),
        audible_api_base_url: nowhere.clone(),
        lrclib_api_base_url: nowhere.clone(),
        deezer_api_base_url: nowhere.clone(),
        itunes_api_base_url: nowhere.clone(),
        tvmaze_api_base_url: nowhere,
        ..Default::default()
    }
}

struct Api {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Api {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let mut req = self
            .http
            .request(method.clone(), format!("{}{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status();
        let text = resp.text().await.unwrap();
        assert!(status.is_success(), "{method} {path} -> {status}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }
    async fn post(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }
    async fn get(&self, path: &str) -> Value {
        self.call(reqwest::Method::GET, path, None).await
    }
}

async fn login(base: &str, password: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}/api/v1/auth/login"))
        .json(&json!({"username": "admin", "password": password, "device_id": "t", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
}

fn tiny_mp4(path: &Path) {
    let ok = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=2:size=160x90:rate=12",
               "-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p",
               "-c:a", "aac", "-movflags", "+faststart"])
        .arg(path)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg failed");
}

/// Uploads `bytes` encrypted to a new MinIO-backed source; returns the item id.
async fn upload_encrypted(api: &Api, minio: &str, library: &Value, bytes: &[u8]) -> String {
    let access = std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
    let secret = std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
    let bucket = format!("prism-backup-{}", prism_core::new_id());
    prism_storage::S3Driver::new(prism_storage::S3Config {
        endpoint_url: Some(minio.to_string()),
        presign_public_endpoint_url: None,
        region: "us-east-1".into(),
        bucket: bucket.clone(),
        root_prefix: prism_core::RelPath::root(),
        path_style: true,
        credentials: prism_storage::S3Credentials {
            access_key_id: access.clone(),
            secret_access_key: secret.clone(),
        },
    })
    .ensure_bucket()
    .await
    .unwrap();
    let conn = api
        .post("/api/v1/admin/storage-connections", json!({
            "name": "MinIO", "endpoint_url": minio, "region": "us-east-1", "bucket": bucket,
            "access_key_id": access, "secret_access_key": secret, "path_style": true,
            "presign_public_endpoint_url": null
        }))
        .await;
    let src = api
        .post("/api/v1/admin/sources", json!({
            "name": "Encrypted S3", "driver_kind": "s3", "storage_connection_id": conn["id"],
            "encrypt_s3": true, "s3_filename_mode": null, "root_path_or_prefix": "movies",
            "access_mode": "read_write", "watch_enabled": false
        }))
        .await;
    let library_id = library["id"].as_str().unwrap();
    let mut sources = library["sources"].as_array().unwrap().clone();
    sources.push(json!({"source_id": src["id"], "priority": 1, "include_globs": [], "exclude_globs": [], "allow_uploads": true}));
    api.call(reqwest::Method::PUT, &format!("/api/v1/admin/libraries/{library_id}/sources"),
        Some(json!({"sources": sources}))).await;
    let up = api
        .post("/api/v1/uploads", json!({
            "target_library_id": library_id, "target_source_id": src["id"],
            "relative_path": "Sealed.Vault.2019.mp4", "plaintext_size_bytes": bytes.len(),
            "chunk_size_bytes": null, "conflict_policy": null, "pre_identified": null
        }))
        .await;
    let enc = &up["encryption"];
    let fk = PrismCryptFileKey::from_parts(
        STANDARD.decode(enc["file_key_b64"].as_str().unwrap()).unwrap().try_into().unwrap(),
        STANDARD.decode(enc["file_salt_b64"].as_str().unwrap()).unwrap().try_into().unwrap(),
        enc["chunk_size_bytes"].as_u64().unwrap() as u32,
    )
    .unwrap();
    let upload_id = up["upload_id"].as_str().unwrap();
    let presign = api.get(&format!("/api/v1/uploads/{upload_id}/parts/1/presign")).await;
    let put = reqwest::Client::new()
        .put(presign["url"].as_str().unwrap())
        .body(encrypt_all(&fk, bytes).unwrap())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag = put.headers()["etag"].to_str().unwrap().trim_matches('"').to_string();
    let done = api
        .post(&format!("/api/v1/uploads/{upload_id}/complete"), json!({
            "parts": [{"part_number": 1, "etag": etag}], "expected_blake3": null
        }))
        .await;
    done["item_ids"][0].as_str().unwrap().to_string()
}

/// Waits until the job queue is empty, so the upload's probe has settled the item.
async fn wait_jobs_idle(api: &Api) {
    for _ in 0..240 {
        let jobs = api.get("/api/v1/admin/jobs").await;
        let busy = jobs.as_array().unwrap().iter().any(|j| j["state"] == "queued" || j["state"] == "running");
        if !busy {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("jobs still running after 60 s");
}

/// Opens a direct S3 playback session and decrypts the object client-side.
async fn fetch_decrypted(api: &Api, item_id: &str) -> Vec<u8> {
    let s = api
        .post("/api/v1/playback/session", json!({
            "item_id": item_id, "media_file_id": null, "start_position_ms": null,
            "audio_stream_index": null, "subtitle_stream_index": null,
            "capabilities": {"video_codecs": ["h264"], "audio_codecs": ["aac"], "containers": ["mp4"],
                             "supports_s3_direct_decrypt": true, "max_bitrate_bps": null}
        }))
        .await;
    assert_eq!(s["delivery"], "s3_direct", "{s}");
    let d = &s["decryption"];
    let fk = PrismCryptFileKey::from_parts(
        STANDARD.decode(d["file_key_b64"].as_str().unwrap()).unwrap().try_into().unwrap(),
        STANDARD.decode(d["file_salt_b64"].as_str().unwrap()).unwrap().try_into().unwrap(),
        d["chunk_size_bytes"].as_u64().unwrap() as u32,
    )
    .unwrap();
    let ct = reqwest::get(s["stream_url"].as_str().unwrap())
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    decrypt_all(&fk, &ct).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_restore_keeps_logins_and_encrypted_files() {
    let work = tempfile::tempdir().unwrap();
    let data = work.path().join("original");
    let restored = work.path().join("restored");
    let media = work.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    let mp4 = media.join("Backup.Test.2024.mp4");
    tiny_mp4(&mp4);
    let mp4_bytes = std::fs::read(&mp4).unwrap();

    // 1. A worker with an admin, a library and (with MinIO) an encrypted S3 file.
    let worker = PrismWorkerHandle::start(config(&data), None).await.unwrap();
    let base = format!("http://{}", worker.local_addr);
    let boot: Value = reqwest::Client::new()
        .post(format!("{base}/api/v1/auth/bootstrap"))
        .json(&json!({"setup_token": null, "username": "admin", "display_name": "Admin",
                      "password": "admin-password", "worker_display_name": "Backup Test"}))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let api = Api { http: reqwest::Client::new(), base: base.clone(), token: boot["access_token"].as_str().unwrap().into() };
    let local = api
        .post("/api/v1/admin/sources", json!({
            "name": "Local", "driver_kind": "local_fs", "storage_connection_id": null,
            "encrypt_s3": false, "s3_filename_mode": "plaintext",
            "root_path_or_prefix": media.to_string_lossy(), "access_mode": "read_only", "watch_enabled": false
        }))
        .await;
    let lib = api
        .post("/api/v1/admin/libraries", json!({
            "name": "Movies", "content_type": "movies", "description": null,
            "default_upload_source_id": null, "default_upload_subpath": null,
            "sources": [{"source_id": local["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
        }))
        .await;
    let lib_id = lib["id"].as_str().unwrap().to_string();
    let minio = std::env::var("PRISM_TEST_MINIO_ENDPOINT").ok();
    let s3_item = match &minio {
        Some(ep) => {
            let id = upload_encrypted(&api, ep, &lib, &mp4_bytes).await;
            wait_jobs_idle(&api).await;
            assert_eq!(fetch_decrypted(&api, &id).await, mp4_bytes);
            Some(id)
        }
        None => {
            eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted S3 half");
            None
        }
    };

    // 2. A live backup while the worker runs.
    let artwork = Path::new("artifacts/fixture/cover.jpg");
    std::fs::create_dir_all(data.join(artwork).parent().unwrap()).unwrap();
    std::fs::write(data.join(artwork), b"fixture cover").unwrap();
    let bak = work.path().join("worker.prismbak");
    let report = backup::create(backup::CreateOptions {
        data_dir: &data,
        database_url: None,
        master_key_hex: None,
        out: &bak,
        passphrase: PASS,
        artifacts: true,
        kdf: KdfParams::fast(),
    })
    .await
    .unwrap();
    assert_eq!(report.manifest.worker_name.as_deref(), Some("Backup Test"));
    let original_key = std::fs::read_to_string(data.join("master.key")).unwrap();
    assert_eq!(report.manifest.kek_fingerprint, keys::fingerprint(&original_key).unwrap());
    let raw = std::fs::read(&bak).unwrap();
    assert!(!raw.windows(original_key.len()).any(|w| w == original_key.as_bytes()), "key in clear");
    assert!(!raw.windows(5).any(|w| w == b"PGDMP"), "database dump in clear");

    let v = backup::verify(&bak, PASS).unwrap();
    assert!(v.dump_entries > 50, "dump lists {} entries", v.dump_entries);
    let wrong = backup::verify(&bak, "not it").err().unwrap().to_string();
    assert_eq!(wrong, "wrong passphrase, or the file is damaged");

    // The binary says the same and exits 1.
    let pass_file = work.path().join("wrong.txt");
    std::fs::write(&pass_file, "not it\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_prism"))
        .args(["backup", "verify"])
        .arg(&bak)
        .arg("--passphrase-file")
        .arg(&pass_file)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("wrong passphrase"), "{out:?}");

    worker.shutdown().await;

    // 3. Restore into a fresh folder; a worker starts on it.
    let manifest = backup::restore(backup::RestoreOptions {
        backup: &bak,
        passphrase: PASS,
        data_dir: &restored,
        database_url: None,
    })
    .await
    .unwrap();
    assert_eq!(manifest.worker_id, report.manifest.worker_id);
    assert!(backup::restore(backup::RestoreOptions {
        backup: &bak,
        passphrase: PASS,
        data_dir: &restored,
        database_url: None,
    })
    .await
    .err()
    .unwrap()
    .to_string()
    .contains("isn't empty"));

    let mut destinations = vec![("managed", config(&restored))];
    if let Ok(url) = std::env::var("PRISM_TEST_RESTORE_DATABASE_URL") {
        let mut external = config(&work.path().join("external"));
        let result = Command::new(env!("CARGO_BIN_EXE_prism"))
            .args(["backup", "restore"])
            .arg(&bak)
            .arg("--data-dir")
            .arg(&external.data_dir)
            .env("DATABASE_URL", &url)
            .env("PRISM_PASSPHRASE", PASS)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        external.database_url = Some(url);
        destinations.push(("external", external));
    }

    for (mode, cfg) in destinations {
        assert_eq!(std::fs::read(cfg.data_dir.join(artwork)).unwrap(), b"fixture cover");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::metadata(cfg.data_dir.join("master.key")).unwrap().permissions();
            assert_eq!(perms.mode() & 0o777, 0o600);
        }
        let insp = inspect::inspect(&cfg.data_dir, cfg.database_url.as_deref()).await.unwrap();
        assert!(insp.migrations.iter().all(|m| m.success) && insp.migrations.len() >= 9);
        assert_eq!(insp.tables.iter().find(|t| t.table == "users").unwrap().rows, 1);

        let worker2 = PrismWorkerHandle::start(cfg, None).await.unwrap();
        let base2 = format!("http://{}", worker2.local_addr);
        assert!(login(&base2, "wrong-password").await.status().is_client_error());
        let auth: Value = login(&base2, "admin-password").await.error_for_status().unwrap().json().await.unwrap();
        let api2 = Api { http: reqwest::Client::new(), base: base2.clone(), token: auth["access_token"].as_str().unwrap().into() };
        let info = api2.get("/api/v1/info").await;
        assert_eq!(Some(info["worker_id"].as_str().unwrap()), report.manifest.worker_id.as_deref());
        let libs = api2.get("/api/v1/libraries").await;
        assert!(libs.as_array().unwrap().iter().any(|l| l["id"] == lib_id.as_str()));
        if let Some(id) = &s3_item {
            assert_eq!(fetch_decrypted(&api2, id).await, mp4_bytes, "decrypted bytes differ after restore");
            eprintln!("Verified {} decrypted bytes after {mode} restore", mp4_bytes.len());
        }
        worker2.shutdown().await;
    }

    // 4. Key escrow round trip.
    let escrow = work.path().join("worker.prismkey");
    let fp = keys::export(&data, None, &escrow, PASS, KdfParams::fast()).unwrap();
    let fresh = work.path().join("fresh");
    match keys::import(&escrow, PASS, &fresh, false).unwrap() {
        keys::Imported::Written(f) => assert_eq!(f, fp),
        keys::Imported::AlreadyPresent(_) => panic!("fresh folder had a key"),
    }
    assert_eq!(std::fs::read_to_string(fresh.join("master.key")).unwrap().trim(), original_key.trim());
    assert!(matches!(keys::import(&escrow, PASS, &restored, false).unwrap(), keys::Imported::AlreadyPresent(_)));
    assert_eq!(
        keys::import(&escrow, "nope", &fresh, false).err().unwrap().to_string(),
        "wrong passphrase, or the file is damaged"
    );
    assert!(backup::verify(&escrow, PASS).err().unwrap().to_string().contains("key escrow file"));
    let other = work.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("master.key"), "ab".repeat(32)).unwrap();
    assert!(keys::import(&escrow, PASS, &other, false).err().unwrap().to_string().contains("--force"));
    assert!(matches!(keys::import(&escrow, PASS, &other, true).unwrap(), keys::Imported::Written(_)));
}
