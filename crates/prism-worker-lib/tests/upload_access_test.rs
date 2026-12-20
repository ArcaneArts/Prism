mod common;

use std::process::Command;
use std::time::Duration;

use common::Harness;
use prism_db::repos::{catalog, storage};
use prism_worker_lib::{analysis, scanner};
use reqwest::{Method, Response, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Importer {
    worker: Harness,
    folder: tempfile::TempDir,
    source: Uuid,
    member: String,
    permissions: String,
}

#[derive(Debug, sqlx::FromRow)]
struct UploadedItem {
    library_id: Uuid,
    id: Uuid,
    title: String,
    identification_state: String,
    video_codec: Option<String>,
}

fn attachment(source: Uuid, enabled: bool) -> Value {
    json!({"source_id": source, "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": enabled})
}

impl Importer {
    async fn start() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let read_only = folder.path().join("read-only");
        std::fs::create_dir(&read_only).unwrap();
        let worker = Harness::start(&read_only, None).await;
        let source = worker.post("/api/v1/admin/sources", json!({
            "name": "Uploads", "driver_kind": "local_fs", "root_path_or_prefix": folder.path(),
            "access_mode": "read_write", "watch_enabled": false
        })).await;
        let account = worker.post("/api/v1/admin/users", json!({
            "username": "member", "display_name": "Member", "password": "member-password", "is_admin": false
        })).await;
        let auth = worker
            .post(
                "/api/v1/auth/login",
                json!({
                    "username": "member", "password": "member-password", "device_id": "laptop",
                    "device_name": "Laptop", "platform": "web"
                }),
            )
            .await;
        let importer = Self {
            worker,
            folder,
            source: serde_json::from_value(source["id"].clone()).unwrap(),
            member: auth["access_token"].as_str().unwrap().to_owned(),
            permissions: format!(
                "/api/v1/admin/users/{}/permissions",
                account["id"].as_str().unwrap()
            ),
        };
        importer.grant("read_write").await;
        importer
    }

    async fn grant(&self, access: &str) {
        self.worker
            .put(
                &self.permissions,
                json!({"permissions": [{
                    "library_id": self.worker.library.id, "access_level": access,
                    "can_delete": false, "can_download": false
                }]}),
            )
            .await;
    }

    async fn attach(&self, enabled: bool) {
        self.worker.put(&format!("/api/v1/admin/libraries/{}/sources", self.worker.library.id),
            json!({"sources": [attachment(self.worker.source.id, true), attachment(self.source, enabled)]})).await;
    }

    async fn create(
        &self,
        library: Option<Uuid>,
        source: Uuid,
        name: &str,
        size: usize,
    ) -> Response {
        self.worker.http.post(format!("{}/api/v1/uploads", self.worker.base))
            .bearer_auth(&self.member).json(&json!({
                "target_library_id": library, "target_source_id": source, "relative_path": name,
                "plaintext_size_bytes": size,
                "pre_identified": {"provider": "manual", "external_id": "custom", "item_kind": "movie", "title": "Curated title"}
            })).send().await.unwrap()
    }

    async fn begin(&self, name: &str, size: usize) -> Uuid {
        let response = self.create(None, self.source, name, size).await;
        let session: Value = response.error_for_status().unwrap().json().await.unwrap();
        serde_json::from_value(session["upload_id"].clone()).unwrap()
    }

    async fn request(&self, token: &str, upload: Uuid, method: Method, bytes: &[u8]) -> Response {
        let suffix = match method {
            Method::POST => "/complete",
            Method::GET => "/parts/1/presign",
            _ => "",
        };
        let request = self
            .worker
            .http
            .request(
                method.clone(),
                format!("{}/api/v1/uploads/{upload}{suffix}", self.worker.base),
            )
            .bearer_auth(token);
        match method {
            Method::POST => request.json(&json!({})),
            Method::PATCH => request.header("Upload-Offset", 0).body(bytes.to_vec()),
            _ => request,
        }
        .send()
        .await
        .unwrap()
    }

    async fn denied(&self, upload: Uuid, expected: StatusCode) {
        for method in [Method::HEAD, Method::PATCH, Method::GET, Method::POST] {
            let response = self
                .request(&self.member, upload, method.clone(), b"data")
                .await;
            assert_eq!(response.status(), expected, "{method}");
        }
    }

    async fn publish(&self, name: &str, bytes: &[u8]) -> Value {
        let upload = self.begin(name, bytes.len()).await;
        let chunk = self
            .request(&self.member, upload, Method::PATCH, bytes)
            .await;
        assert_eq!(chunk.status(), StatusCode::NO_CONTENT);
        let complete = self.request(&self.member, upload, Method::POST, &[]).await;
        assert_eq!(complete.status(), StatusCode::CREATED);
        assert_eq!(std::fs::read(self.folder.path().join(name)).unwrap(), bytes);
        complete.json().await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplicate_names_reserve_distinct_paths_and_never_replace_originals() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let folder = importer.folder.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let original = folder.join("one.take.mp4");
    std::fs::write(&original, b"original").unwrap();
    let create = || async {
        importer
            .create(None, importer.source, "folder/one.take.mp4", 4)
            .await
            .error_for_status()
            .unwrap()
            .json::<prism_protocol::UploadSessionResponse>()
            .await
            .unwrap()
    };
    let (mut first, mut second) = tokio::join!(create(), create());
    if first.relative_path > second.relative_path {
        std::mem::swap(&mut first, &mut second);
    }
    assert_eq!(first.relative_path, "folder/one.take (2).mp4");
    assert_eq!(second.relative_path, "folder/one.take (3).mp4");
    for (session, bytes) in [(&second, b"last"), (&first, b"next")] {
        let response = importer
            .request(&importer.member, session.upload_id, Method::PATCH, bytes)
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let response = importer
            .request(&importer.member, session.upload_id, Method::POST, &[])
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let path = importer.folder.path().join(&session.relative_path);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    assert_eq!(std::fs::read(original).unwrap(), b"original");
    let pending = create().await;
    assert_eq!(pending.relative_path, "folder/one.take (4).mp4");
    let path = importer.folder.path().join(&pending.relative_path);
    std::fs::write(&path, b"late arrival").unwrap();
    let response = importer
        .request(&importer.member, pending.upload_id, Method::PATCH, b"test")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = importer
        .request(&importer.member, pending.upload_id, Method::POST, &[])
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let response = importer
        .request(&importer.member, pending.upload_id, Method::DELETE, &[])
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(std::fs::read(path).unwrap(), b"late arrival");
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_duplicates_preserve_both_keys_and_plaintext_sizes_across_scans() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let harness = Harness::start(media.path(), None).await;
    let state = &harness.worker.state;
    state
        .jobs_paused
        .store(true, std::sync::atomic::Ordering::Relaxed);
    for mode in ["object_id", "plaintext"] {
        let source =
            common::encrypted_minio_source(&harness, &endpoint, "prism-duplicates", "files").await;
        let source_id: Uuid = serde_json::from_value(source["id"].clone()).unwrap();
        sqlx::query("UPDATE sources SET s3_filename_mode = $2 WHERE id = $1")
            .bind(source_id)
            .bind(mode)
            .execute(state.db.pool())
            .await
            .unwrap();
        let source_row = storage::get_source(state.db.pool(), source_id)
            .await
            .unwrap()
            .unwrap();
        let driver = state.resolve_source_driver(&source_row).await.unwrap();
        let contents: [(&str, &[u8]); 2] = [("film.mp4", b"first"), ("film (2).mp4", b"second")];
        for (_, bytes) in contents {
            common::upload_encrypted(&harness, &source["id"], "film.mp4", bytes).await;
        }
        for pass in 0..3 {
            if pass > 0 {
                let scan = scanner::scan_source(state, source_id).await.unwrap();
                assert_eq!(scan.newly_discovered, 0, "{mode} rescan {pass}");
            }
            let rows: Vec<Uuid> = sqlx::query_scalar(
                "SELECT id FROM source_objects WHERE source_id = $1 ORDER BY size_bytes",
            )
            .bind(source_id)
            .fetch_all(state.db.pool())
            .await
            .unwrap();
            assert_eq!(rows.len(), 2, "{mode} pass {pass}");
            for (object, (expected, bytes)) in rows.into_iter().zip(contents) {
                let file = catalog::get_media_file_for_source_object(state.db.pool(), object)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(file.relative_path, expected);
                assert_eq!(file.size_bytes, bytes.len() as i64);
                assert_eq!(file.storage_key == expected, mode == "plaintext");
                let read = analysis::read_file_range(state, &file, &driver, 0..bytes.len() as u64)
                    .await
                    .unwrap();
                assert_eq!(read.as_ref(), bytes);
            }
        }
    }
    harness.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_an_enabled_writable_attachment_can_receive_uploads() {
    let importer = Importer::start().await;
    let library = Some(importer.worker.library.id);
    let unrelated = importer
        .create(library, importer.source, "unrelated.mp4", 4)
        .await
        .status();
    importer.attach(false).await;
    let disabled = importer
        .create(library, importer.source, "disabled.mp4", 4)
        .await
        .status();
    let implicit = importer
        .create(None, importer.source, "implicit.mp4", 4)
        .await
        .status();
    let read_only = importer
        .create(library, importer.worker.source.id, "original.mp4", 4)
        .await
        .status();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM upload_sessions")
        .fetch_one(importer.worker.worker.state.db.pool())
        .await
        .unwrap();
    importer.worker.worker.shutdown().await;
    assert_eq!(
        [unrelated, disabled, implicit, read_only],
        [StatusCode::FORBIDDEN; 4]
    );
    assert_eq!(count, 0);
    assert!(!importer.folder.path().join(".prism-tmp").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_cannot_outlive_its_grant_profile_attachment_or_expiry() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let upload = importer.begin("test.mp4", 4).await;
    importer.grant("read").await;
    importer.denied(upload, StatusCode::FORBIDDEN).await;
    importer.grant("read_write").await;
    importer.attach(false).await;
    importer.denied(upload, StatusCode::FORBIDDEN).await;
    importer.attach(true).await;
    let worker = &importer.worker;
    let head = importer
        .request(&importer.member, upload, Method::HEAD, &[])
        .await;
    assert_eq!(head.headers()["Upload-Offset"], "0");
    let kids = worker
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false}),
        )
        .await;
    worker
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id": kids["id"]}),
        )
        .await;
    for method in [
        Method::HEAD,
        Method::PATCH,
        Method::POST,
        Method::GET,
        Method::DELETE,
    ] {
        let response = importer
            .request(&worker.token, upload, method.clone(), b"data")
            .await;
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "admin subprofile {method}"
        );
    }
    let child = worker
        .http
        .post(format!("{}/api/v1/uploads", worker.base))
        .bearer_auth(&worker.token)
        .json(&json!({"target_source_id": importer.source,
            "relative_path": "child.mp4", "plaintext_size_bytes": 4}))
        .send()
        .await
        .unwrap();
    assert_eq!(child.status(), StatusCode::FORBIDDEN);
    let targets = worker
        .http
        .get(format!("{}/api/v1/uploads/targets", worker.base))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap();
    assert_eq!(targets.status(), StatusCode::FORBIDDEN);
    sqlx::query("UPDATE upload_sessions SET expires_at = NOW() WHERE id = $1")
        .bind(upload)
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    importer.denied(upload, StatusCode::CONFLICT).await;
    let abort = importer
        .request(&importer.member, upload, Method::DELETE, &[])
        .await;
    assert_eq!(abort.status(), StatusCode::NO_CONTENT);
    importer.denied(upload, StatusCode::CONFLICT).await;
    assert!(!importer.folder.path().join("test.mp4").exists());
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_library_does_not_rebind_and_admin_can_only_cancel() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let worker = &importer.worker;
    let upload = importer.begin("unbound.mp4", 4).await;
    for method in [Method::HEAD, Method::PATCH, Method::GET, Method::POST] {
        let response = importer
            .request(&worker.token, upload, method.clone(), b"data")
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "admin {method}");
    }
    sqlx::query("UPDATE upload_sessions SET target_library_id = NULL WHERE id = $1")
        .bind(upload)
        .execute(worker.worker.state.db.pool())
        .await
        .unwrap();
    importer.denied(upload, StatusCode::FORBIDDEN).await;
    for _ in 0..2 {
        let abort = importer
            .request(&worker.token, upload, Method::DELETE, &[])
            .await;
        assert_eq!(abort.status(), StatusCode::NO_CONTENT);
    }
    importer.denied(upload, StatusCode::CONFLICT).await;
    assert!(!importer.folder.path().join("unbound.mp4").exists());
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s3_part_signature_cannot_outlive_upload() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let importer = Importer::start().await;
    let worker = &importer.worker;
    let source =
        common::encrypted_minio_source(worker, &endpoint, "prism-upload-ttl", "files").await;
    let targets: Value = worker.get("/api/v1/uploads/targets").await;
    assert_eq!(
        targets,
        json!([{
            "library_id": worker.library.id, "source_id": source["id"], "name": source["name"],
            "driver_kind": "s3", "encrypt_s3": true
        }])
    );
    let session: Value = importer
        .create(
            None,
            serde_json::from_value(source["id"].clone()).unwrap(),
            "short.mp4",
            4,
        )
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let upload: Uuid = serde_json::from_value(session["upload_id"].clone()).unwrap();
    let expires: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "UPDATE upload_sessions SET expires_at = NOW() + INTERVAL '90 seconds' WHERE id = $1 RETURNING expires_at"
    ).bind(upload).fetch_one(worker.worker.state.db.pool()).await.unwrap();
    let signed: prism_protocol::PresignUploadPartResponse = importer
        .request(&importer.member, upload, Method::GET, &[])
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(signed.expires_at <= expires);
    let url = reqwest::Url::parse(&signed.url).unwrap();
    let ttl: u64 = url
        .query_pairs()
        .find(|(key, _)| key.eq_ignore_ascii_case("x-amz-expires"))
        .unwrap()
        .1
        .parse()
        .unwrap();
    assert!((1..=90).contains(&ttl));
    worker
        .http
        .put(url)
        .body("data")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    importer.grant("read").await;
    importer.denied(upload, StatusCode::FORBIDDEN).await;
    let abort = importer
        .request(&importer.member, upload, Method::DELETE, &[])
        .await;
    assert_eq!(abort.status(), StatusCode::NO_CONTENT);
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_source_does_not_share_manual_metadata_or_return_sibling_ids() {
    let importer = Importer::start().await;
    let worker = &importer.worker;
    let sibling = worker
        .post(
            "/api/v1/admin/libraries",
            json!({"name": "Private", "content_type": "mixed",
        "sources": [attachment(importer.source, true)]}),
        )
        .await;
    importer.attach(true).await;
    let movie = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=s=160x90:d=1",
            "-c:v",
            "libx264",
            "-f",
            "matroska",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(movie.status.success());
    let published = importer.publish("Sample (2010).mkv", &movie.stdout).await;
    let item_ids = published["item_ids"].as_array().unwrap();
    assert_eq!(item_ids.len(), 1);
    let upload: Uuid = serde_json::from_value(published["upload_id"].clone()).unwrap();
    let abort = importer
        .request(&importer.member, upload, Method::DELETE, &[])
        .await;
    assert_eq!(abort.status(), StatusCode::CONFLICT);
    let subs = importer
        .publish(
            "Sample (2010).en.srt",
            b"1\n00:00:00,000 --> 00:00:00,900\nHello\n",
        )
        .await;
    assert_eq!(subs["item_ids"], published["item_ids"]);
    let object: Uuid = serde_json::from_value(published["source_object_id"].clone()).unwrap();
    let pool = worker.worker.state.db.pool();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let rows: Vec<UploadedItem> = sqlx::query_as(
            "SELECT mi.library_id, mi.id, mi.title, mi.identification_state, mf.video_codec
             FROM media_items mi JOIN media_files mf ON mf.item_id = mi.id WHERE mf.source_object_id = $1"
        ).bind(object).fetch_all(pool).await.unwrap();
        assert_eq!(rows.len(), 2);
        let target = rows
            .iter()
            .find(|row| row.library_id == worker.library.id)
            .unwrap();
        assert_eq!(json!(target.id), item_ids[0]);
        assert_eq!(target.title, "Curated title");
        assert_eq!(target.identification_state, "manual");
        let other = rows
            .iter()
            .find(|row| json!(row.library_id) == sibling["id"])
            .unwrap();
        assert_ne!(other.title, "Curated title");
        assert_ne!(other.identification_state, "manual");
        if rows
            .iter()
            .all(|row| row.video_codec.as_deref() == Some("h264"))
        {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{rows:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    importer.worker.worker.shutdown().await;
}
