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
    member_id: Uuid,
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
    async fn restart(mut self) -> Self {
        let config = (*self.worker.worker.state.config).clone();
        self.worker.worker.shutdown().await;
        self.worker.worker = prism_worker_lib::PrismWorkerHandle::start(config, None)
            .await
            .unwrap();
        self.worker.base = format!("http://{}", self.worker.worker.local_addr);
        self
    }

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
            member_id: serde_json::from_value(account["id"].clone()).unwrap(),
        };
        importer.grant("read_write").await;
        importer
    }

    async fn grant(&self, access: &str) {
        self.worker
            .put(
                &format!("/api/v1/admin/users/{}/permissions", self.member_id),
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

    async fn patch(&self, upload: Uuid, offsets: &[&str], bytes: &[u8]) -> Response {
        let mut request = self
            .worker
            .http
            .patch(format!("{}/api/v1/uploads/{upload}", self.worker.base))
            .bearer_auth(&self.member);
        for offset in offsets {
            request = request.header("Upload-Offset", *offset);
        }
        request.body(bytes.to_vec()).send().await.unwrap()
    }

    async fn staged_path(&self, upload: Uuid) -> std::path::PathBuf {
        let session = catalog::get_upload_session(self.worker.worker.state.db.pool(), upload)
            .await
            .unwrap()
            .unwrap();
        session.staging_handle.unwrap().into()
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
async fn account_removal_preserves_partial_uploads_until_admin_cancellation() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    importer.publish("complete.mp4", b"original").await;
    let upload = importer.begin("partial.mp4", 8).await;
    let worker = &importer.worker;
    let stage = importer.staged_path(upload).await;
    let chunk = importer.patch(upload, &["0"], b"part").await;
    assert_eq!(chunk.status(), StatusCode::NO_CONTENT);
    let url = format!("{}/api/v1/admin/users/{}", worker.base, importer.member_id);
    let delete = || worker.http.delete(&url).bearer_auth(&worker.token).send();
    let rejected = delete().await.unwrap();
    assert_eq!(rejected.status(), StatusCode::CONFLICT);
    let conflict: Value = rejected.json().await.unwrap();
    let message = conflict["message"].as_str().unwrap();
    assert!(message.contains("disable") && message.contains(&upload.to_string()));
    assert_eq!(conflict["code"], "conflict");
    let session = catalog::get_upload_session(worker.worker.state.db.pool(), upload)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        conflict["blocking_upload"],
        json!({
            "upload_id": upload, "relative_path": "partial.mp4", "username": "member",
            "source_name": "Uploads", "expires_at": session.expires_at
        })
    );
    assert_eq!(std::fs::read(&stage).unwrap(), b"part");
    worker
        .http
        .patch(&url)
        .bearer_auth(&worker.token)
        .json(&json!({"is_disabled":true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    importer.denied(upload, StatusCode::UNAUTHORIZED).await;
    let cancelled = importer
        .request(&worker.token, upload, Method::DELETE, &[])
        .await;
    assert_eq!(cancelled.status(), StatusCode::NO_CONTENT);
    assert!(!stage.exists());
    assert_eq!(delete().await.unwrap().status(), StatusCode::NO_CONTENT);
    worker
        .http
        .delete(format!(
            "{}/api/v1/admin/sources/{}",
            worker.base, importer.source
        ))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        std::fs::read(importer.folder.path().join("complete.mp4")).unwrap(),
        b"original"
    );
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn account_removal_and_upload_reservation_leave_no_orphan() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let worker = &importer.worker;
    let pool = worker.worker.state.db.pool();
    // An unrelated scan waiting to update its own source must not count as
    // either request contending for the member's account.
    let mut other = pool.begin().await.unwrap();
    let source = worker.source.id;
    let background: i32 =
        sqlx::query_scalar("SELECT pg_backend_pid() FROM sources WHERE id = $1 FOR UPDATE")
            .bind(source)
            .fetch_one(&mut *other)
            .await
            .unwrap();
    let scan = sqlx::query("UPDATE sources SET last_scanned_at = NOW() WHERE id = $1")
        .bind(source)
        .execute(pool);
    let race = async {
        common::wait_for_blocked_writers(pool, background, 1).await;
        account_removal_races_upload(&importer).await;
        other.commit().await.unwrap();
    };
    let (updated, ()) = tokio::join!(scan, race);
    assert_eq!(updated.unwrap().rows_affected(), 1);
    importer.worker.worker.shutdown().await;
}

async fn account_removal_races_upload(importer: &Importer) {
    let worker = &importer.worker;
    let pool = worker.worker.state.db.pool();
    for remove_first in [false, true] {
        let mut barrier = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
            .bind(importer.member_id)
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
        let create = worker
            .http
            .post(format!("{}/api/v1/uploads", worker.base))
            .bearer_auth(&importer.member)
            .json(&json!({
                "target_library_id":worker.library.id, "target_source_id":importer.source,
                "relative_path":"new.mp4", "plaintext_size_bytes":8,
            }));
        let remove = worker
            .http
            .delete(format!(
                "{}/api/v1/admin/users/{}",
                worker.base, importer.member_id
            ))
            .bearer_auth(&worker.token);
        if remove_first {
            let (deleted, rejected) = common::race_requests(pool, barrier, remove, create).await;
            assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
            assert_eq!(rejected.status(), StatusCode::CONFLICT);
        } else {
            let (created, rejected) = common::race_requests(pool, barrier, create, remove).await;
            assert_eq!(created.status(), StatusCode::CREATED);
            assert_eq!(rejected.status(), StatusCode::CONFLICT);
            let receipt: Value = created.json().await.unwrap();
            let upload = serde_json::from_value(receipt["upload_id"].clone()).unwrap();
            let cancel = importer
                .request(&worker.token, upload, Method::DELETE, &[])
                .await;
            assert_eq!(cancel.status(), StatusCode::NO_CONTENT);
        }
        let staging = importer.folder.path().join(".prism-tmp");
        assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_chunks_reject_bad_offsets_and_incomplete_publication() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    for (size, chunk) in [(u64::MAX, 1), (1, 0), (1, u32::MAX)] {
        let response = importer
            .worker
            .http
            .post(format!("{}/api/v1/uploads", importer.worker.base))
            .bearer_auth(&importer.member)
            .json(&json!({
                "target_source_id": importer.source, "relative_path": "invalid.mp4",
                "plaintext_size_bytes": size, "chunk_size_bytes": chunk
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{size}/{chunk}");
    }
    let upload = importer.begin("partial.mp4", 8).await;
    let staged = importer.staged_path(upload).await;
    let destination = importer.folder.path().join("partial.mp4");
    for offsets in [
        &[][..],
        &["no"],
        &["+0"],
        &["0", "0"],
        &["18446744073709551616"],
    ] {
        let response = importer.patch(upload, offsets, b"bad").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{offsets:?}");
    }
    assert_eq!(
        importer.patch(upload, &["0"], b"").await.status(),
        StatusCode::BAD_REQUEST
    );
    let accepted = importer.patch(upload, &["0"], b"good").await;
    assert_eq!(accepted.status(), StatusCode::NO_CONTENT);
    assert_eq!(accepted.headers()["Upload-Offset"], "4");
    for offset in ["0", "6", "18446744073709551615"] {
        assert_eq!(
            importer.patch(upload, &[offset], b"bad!").await.status(),
            StatusCode::CONFLICT
        );
    }
    assert_eq!(
        importer.patch(upload, &["4"], b"extra").await.status(),
        StatusCode::BAD_REQUEST
    );
    let finish = || importer.request(&importer.member, upload, Method::POST, &[]);
    assert_eq!(finish().await.status(), StatusCode::CONFLICT);
    assert!(!destination.exists());
    assert_eq!(std::fs::read(&staged).unwrap(), b"good");
    std::fs::write(&staged, b"go").unwrap();
    assert_eq!(
        importer.patch(upload, &["4"], b"data").await.status(),
        StatusCode::CONFLICT
    );
    std::fs::write(&staged, b"good-uncommitted").unwrap();
    assert_eq!(
        importer.patch(upload, &["4"], b"data").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(std::fs::read(&staged).unwrap(), b"gooddata");
    for wrong in [&b"short"[..], b"gooddataextra"] {
        std::fs::write(&staged, wrong).unwrap();
        assert_eq!(finish().await.status(), StatusCode::CONFLICT);
        assert!(!destination.exists());
    }
    std::fs::write(&staged, b"gooddata").unwrap();
    let checked = |bytes: &[u8]| {
        importer
            .worker
            .http
            .post(format!(
                "{}/api/v1/uploads/{upload}/complete",
                importer.worker.base
            ))
            .bearer_auth(&importer.member)
            .json(&json!({"expected_blake3": blake3::hash(bytes).to_hex().to_string()}))
            .send()
    };
    assert_eq!(
        checked(b"wrong").await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let row = catalog::get_upload_session(importer.worker.worker.state.db.pool(), upload)
        .await
        .unwrap()
        .unwrap();
    assert!(row.local_publication_digest.is_none());
    assert!(!destination.exists());
    assert_eq!(
        checked(b"gooddata").await.unwrap().status(),
        StatusCode::CREATED
    );
    assert_eq!(std::fs::read(destination).unwrap(), b"gooddata");
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_chunks_resume_at_the_acknowledged_offset_after_restart() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let prefix = vec![35; 5 * 1024 * 1024];
    let upload = importer.begin("large.mp4", prefix.len() + 4).await;
    let response = importer.patch(upload, &["0"], &prefix).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let importer = importer.restart().await;
    let head = importer
        .request(&importer.member, upload, Method::HEAD, &[])
        .await;
    assert_eq!(head.status(), StatusCode::NO_CONTENT);
    assert_eq!(head.headers()["Upload-Offset"], prefix.len().to_string());
    let offset = prefix.len().to_string();
    let offsets = [offset.as_str()];
    let (first, second) = tokio::join!(
        importer.patch(upload, &offsets, b"tail"),
        importer.patch(upload, &offsets, b"last")
    );
    let tail = match (first.status(), second.status()) {
        (StatusCode::NO_CONTENT, StatusCode::CONFLICT) => b"tail",
        (StatusCode::CONFLICT, StatusCode::NO_CONTENT) => b"last",
        pair => panic!("expected a single winner: {pair:?}"),
    };
    let complete = importer
        .request(&importer.member, upload, Method::POST, &[])
        .await;
    assert_eq!(complete.status(), StatusCode::CREATED);
    let saved = std::fs::read(importer.folder.path().join("large.mp4")).unwrap();
    assert!(saved.starts_with(&prefix));
    assert_eq!(&saved[prefix.len()..], tail);
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoked_during_local_verification_does_not_publish() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let upload = importer.begin("limited.mp4", 4).await;
    assert_eq!(
        importer.patch(upload, &["0"], b"data").await.status(),
        StatusCode::NO_CONTENT
    );
    let pool = importer.worker.worker.state.db.pool();
    sqlx::raw_sql(
        "CREATE FUNCTION revoke_after_hash() RETURNS TRIGGER LANGUAGE plpgsql AS $$
         BEGIN
             UPDATE user_library_permissions SET access_level = 'read'
             WHERE user_id = NEW.user_id AND library_id = NEW.target_library_id;
             RETURN NEW;
         END $$;
         CREATE TRIGGER revoke_after_hash AFTER UPDATE OF local_publication_digest ON upload_sessions
         FOR EACH ROW EXECUTE FUNCTION revoke_after_hash();",
    ).execute(pool).await.unwrap();
    let complete = || importer.request(&importer.member, upload, Method::POST, &[]);
    assert_eq!(complete().await.status(), StatusCode::FORBIDDEN);
    let target = importer.folder.path().join("limited.mp4");
    assert!(!target.exists());
    let stage = importer.staged_path(upload).await;
    assert_eq!(std::fs::read(&stage).unwrap(), b"data");
    importer.grant("read_write").await;
    std::fs::write(&stage, b"edit").unwrap();
    assert_eq!(complete().await.status(), StatusCode::CONFLICT);
    assert!(!target.exists());
    std::fs::write(&stage, b"data").unwrap();
    assert_eq!(complete().await.status(), StatusCode::CREATED);
    assert_eq!(std::fs::read(target).unwrap(), b"data");
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_local_publish_retries_without_stealing_another_file() {
    let importer = Importer::start().await;
    importer
        .worker
        .worker
        .state
        .jobs_paused
        .store(true, std::sync::atomic::Ordering::Relaxed);
    importer.attach(true).await;
    let pool = importer.worker.worker.state.db.pool();
    sqlx::query("ALTER TABLE source_objects ADD CONSTRAINT stop_after_publish CHECK (etag_or_mtime IS NULL)")
        .execute(pool).await.unwrap();
    let mut uploads = Vec::new();
    for name in ["movie.mp4", "replaced.mp4", "expired.mp4"] {
        let upload = importer.begin(name, 8).await;
        assert_eq!(
            importer.patch(upload, &["0"], b"original").await.status(),
            StatusCode::NO_CONTENT
        );
        let result = importer
            .request(&importer.member, upload, Method::POST, &[])
            .await;
        assert_eq!(result.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            std::fs::read(importer.folder.path().join(name)).unwrap(),
            b"original"
        );
        uploads.push(upload);
    }
    sqlx::query("ALTER TABLE source_objects DROP CONSTRAINT stop_after_publish")
        .execute(pool)
        .await
        .unwrap();
    let [movie, replaced, expired]: [Uuid; 3] = uploads.try_into().unwrap();
    sqlx::query("UPDATE upload_sessions SET expires_at = NOW() - INTERVAL '1 hour' WHERE id = $1")
        .bind(expired)
        .execute(pool)
        .await
        .unwrap();
    scanner::scan_source(&importer.worker.worker.state, importer.source)
        .await
        .unwrap();
    let claimed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM source_objects WHERE source_id = $1")
            .bind(importer.source)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(claimed, 0, "scan claimed unpublished files");
    let importer = importer.restart().await;
    let destination = importer.folder.path().join("replaced.mp4");
    std::fs::remove_file(&destination).unwrap();
    std::fs::write(&destination, b"new file").unwrap();
    let request = |upload, method| importer.request(&importer.member, upload, method, &[]);
    assert_eq!(
        request(replaced, Method::POST).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(replaced, Method::DELETE).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(std::fs::read(destination).unwrap(), b"new file");
    assert_eq!(
        request(movie, Method::DELETE).await.status(),
        StatusCode::CONFLICT
    );
    importer.grant("read").await;
    assert_eq!(
        request(movie, Method::POST).await.status(),
        StatusCode::FORBIDDEN
    );
    importer.grant("read_write").await;
    let wrong_hash = importer
        .worker
        .http
        .post(format!(
            "{}/api/v1/uploads/{movie}/complete",
            importer.worker.base
        ))
        .bearer_auth(&importer.member)
        .json(&json!({"expected_blake3": blake3::hash(b"new file").to_hex().to_string()}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_hash.status(), StatusCode::CONFLICT);
    let retry = request(movie, Method::POST).await;
    assert_eq!(
        retry.status(),
        StatusCode::CREATED,
        "{}",
        retry.text().await.unwrap()
    );
    assert_eq!(
        request(expired, Method::POST).await.status(),
        StatusCode::CONFLICT
    );
    let pool = importer.worker.worker.state.db.pool();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let row = catalog::get_upload_session(pool, expired)
                .await
                .unwrap()
                .unwrap();
            assert_ne!(row.state, "aborted");
            if row.state == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    scanner::scan_source(&importer.worker.worker.state, importer.source)
        .await
        .unwrap();
    for name in ["movie.mp4", "expired.mp4"] {
        let entries = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT files.id, items.title FROM attached_media_files files JOIN media_items items ON items.id = files.item_id
             WHERE files.source_id = $1 AND files.relative_path = $2",
        ).bind(importer.source).bind(name).fetch_all(pool).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].1 == "Curated title", name == "movie.mp4");
        let bytes = importer
            .worker
            .http
            .get(format!(
                "{}/api/v1/stream/{}",
                importer.worker.base, entries[0].0
            ))
            .bearer_auth(&importer.member)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(bytes.as_ref(), b"original");
    }
    assert_eq!(
        std::fs::read_dir(importer.folder.path().join(".prism-tmp"))
            .unwrap()
            .count(),
        0
    );
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplicate_completions_replay_only_for_the_authorized_uploader() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let upload = importer.begin("retry.mp4", 4).await;
    assert_eq!(
        importer.patch(upload, &["0"], b"data").await.status(),
        StatusCode::NO_CONTENT
    );
    let finish = || importer.request(&importer.member, upload, Method::POST, &[]);
    let (first, second) = tokio::join!(finish(), finish());
    assert_eq!(
        (first.status(), second.status()),
        (StatusCode::CREATED, StatusCode::CREATED)
    );
    let receipt: Value = first.json().await.unwrap();
    assert_eq!(second.json::<Value>().await.unwrap(), receipt);
    let item: Uuid = serde_json::from_value(receipt["item_ids"][0].clone()).unwrap();
    let pool = importer.worker.worker.state.db.pool();
    sqlx::query("UPDATE media_items SET title = 'Edited', metadata_locked = TRUE WHERE id = $1")
        .bind(item)
        .execute(pool)
        .await
        .unwrap();
    let importer = importer.restart().await;
    let pool = importer.worker.worker.state.db.pool();
    let finish = || importer.request(&importer.member, upload, Method::POST, &[]);
    let replay = finish().await;
    assert_eq!(replay.status(), StatusCode::CREATED);
    assert_eq!(replay.json::<Value>().await.unwrap(), receipt);
    let items: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, title FROM media_items")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(items, vec![(item, "Edited".to_owned())]);
    assert_eq!(
        std::fs::read(importer.folder.path().join("retry.mp4")).unwrap(),
        b"data"
    );
    assert_eq!(
        importer
            .request(&importer.worker.token, upload, Method::POST, &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    for method in [Method::HEAD, Method::PATCH, Method::GET, Method::DELETE] {
        assert_eq!(
            importer
                .request(&importer.member, upload, method, &[])
                .await
                .status(),
            StatusCode::CONFLICT
        );
    }
    importer.grant("read").await;
    assert_eq!(finish().await.status(), StatusCode::FORBIDDEN);
    importer.grant("read_write").await;
    importer.attach(false).await;
    assert_eq!(finish().await.status(), StatusCode::FORBIDDEN);
    importer.attach(true).await;
    let different = importer
        .worker
        .http
        .post(format!(
            "{}/api/v1/uploads/{upload}/complete",
            importer.worker.base
        ))
        .bearer_auth(&importer.member)
        .json(&json!({"expected_blake3": blake3::hash(b"edit").to_hex().to_string()}))
        .send()
        .await
        .unwrap();
    assert_eq!(different.status(), StatusCode::CONFLICT);
    sqlx::query("UPDATE upload_sessions SET expires_at = NOW() WHERE id = $1")
        .bind(upload)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(finish().await.status(), StatusCode::CONFLICT);
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn completion_resumes_filing_without_reapplying_a_manual_match() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    let upload = importer.begin("filed.mp4", 4).await;
    assert_eq!(
        importer.patch(upload, &["0"], b"data").await.status(),
        StatusCode::NO_CONTENT
    );
    let pool = importer.worker.worker.state.db.pool();
    sqlx::raw_sql(
        "CREATE FUNCTION stop_receipt() RETURNS trigger AS $$
         BEGIN RAISE EXCEPTION 'simulated database outage'; END $$ LANGUAGE plpgsql;
         CREATE TRIGGER stop_receipt BEFORE UPDATE ON upload_completions
         FOR EACH ROW EXECUTE FUNCTION stop_receipt();",
    )
    .execute(pool)
    .await
    .unwrap();
    let failed = importer
        .request(&importer.member, upload, Method::POST, &[])
        .await;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let (object, item): (Uuid, Uuid) = sqlx::query_as(
        "SELECT receipt.source_object_id, mf.item_id FROM upload_completions receipt
         JOIN media_files mf USING (source_object_id) JOIN media_items mi ON mi.id = mf.item_id
         WHERE receipt.upload_id = $1 AND receipt.item_ids IS NULL AND mi.title = 'Curated title'",
    )
    .bind(upload)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("DROP TRIGGER stop_receipt ON upload_completions")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE media_items SET title = 'Edited', metadata_locked = TRUE WHERE id = $1")
        .bind(item)
        .execute(pool)
        .await
        .unwrap();
    let importer = importer.restart().await;
    let finish = || importer.request(&importer.member, upload, Method::POST, &[]);
    let expected = json!({"upload_id": upload, "source_object_id": object, "item_ids": [item]});
    for _ in 0..2 {
        let reply = finish().await;
        assert_eq!(reply.status(), StatusCode::CREATED);
        assert_eq!(reply.json::<Value>().await.unwrap(), expected);
    }
    let pool = importer.worker.worker.state.db.pool();
    let items: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, title FROM media_items")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(items, vec![(item, "Edited".to_owned())]);
    sqlx::query("DELETE FROM media_files WHERE item_id = $1")
        .bind(item)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(finish().await.status(), StatusCode::CONFLICT);
    importer.worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_chunks_finish_or_cancel_but_never_both() {
    let importer = Importer::start().await;
    importer.attach(true).await;
    for index in 0..5 {
        let name = format!("race-{index}.mp4");
        let destination = importer.folder.path().join(&name);
        let upload = importer.begin(&name, 4).await;
        let staged = importer.staged_path(upload).await;
        assert_eq!(
            importer.patch(upload, &["0"], b"data").await.status(),
            StatusCode::NO_CONTENT
        );
        let (finish, cancel) = tokio::join!(
            importer.request(&importer.member, upload, Method::POST, &[]),
            importer.request(&importer.member, upload, Method::DELETE, &[])
        );
        let session = catalog::get_upload_session(importer.worker.worker.state.db.pool(), upload)
            .await
            .unwrap()
            .unwrap();
        match (finish.status(), cancel.status()) {
            (StatusCode::CREATED, StatusCode::CONFLICT) => {
                assert_eq!(session.state, "completed");
                assert_eq!(std::fs::read(destination).unwrap(), b"data");
            }
            (StatusCode::CONFLICT, StatusCode::NO_CONTENT) => {
                assert_eq!(session.state, "aborted");
                assert!(!destination.exists());
            }
            pair => panic!("expected a single terminal operation: {pair:?}"),
        }
        assert!(!staged.exists());
    }
    importer.worker.worker.shutdown().await;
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
    for token in [&importer.member, &worker.token] {
        for path in [
            format!("users/{}", importer.member_id),
            format!("sources/{}", importer.source),
        ] {
            let denied = worker
                .http
                .delete(format!("{}/api/v1/admin/{path}", worker.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(denied.status(), StatusCode::FORBIDDEN);
            let body: Value = denied.json().await.unwrap();
            assert!(body.get("blocking_upload").is_none());
            assert!(!body.to_string().contains("test.mp4"));
        }
    }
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
    for receipt in [&published, &subs] {
        let session = serde_json::from_value(receipt["upload_id"].clone()).unwrap();
        let replay = importer
            .request(&importer.member, session, Method::POST, &[])
            .await;
        assert_eq!(replay.status(), StatusCode::CREATED);
        assert_eq!(replay.json::<Value>().await.unwrap(), *receipt);
    }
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
        if other.identification_state != "pending"
            && rows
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repeated_reservation_returns_the_first_session() {
    let importer = Importer::start().await;
    let worker = &importer.worker;
    let minio = std::env::var("PRISM_TEST_MINIO_ENDPOINT").ok();
    for endpoint in std::iter::once(None).chain(minio.map(Some)) {
        // Attaching one of the sources detaches the other.
        let source: Uuid = if let Some(endpoint) = endpoint {
            let source =
                common::encrypted_minio_source(worker, &endpoint, "prism-reserve", "files").await;
            serde_json::from_value(source["id"].clone()).unwrap()
        } else {
            importer.attach(true).await;
            importer.source
        };
        let upload = Uuid::new_v4();
        let reserve = |token: &str, size: usize| {
            worker
                .http
                .post(format!("{}/api/v1/uploads", worker.base))
                .bearer_auth(token)
                .json(&json!({
                    "upload_id": upload, "target_source_id": source,
                    "relative_path": "film.mp4", "plaintext_size_bytes": size,
                }))
                .send()
        };
        // The reply to the first request can be lost while it is still being handled.
        let (first, again) =
            tokio::join!(reserve(&importer.member, 4), reserve(&importer.member, 4));
        let first: Value = first
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let again: Value = again
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(first["upload_id"], json!(upload));
        assert_eq!(first["relative_path"], "film.mp4");
        for field in [
            "upload_id",
            "relative_path",
            "chunk_size_bytes",
            "direct_s3_multipart",
        ] {
            assert_eq!(first[field], again[field], "{field}");
        }
        for field in ["file_key_b64", "file_salt_b64", "ciphertext_size_bytes"] {
            assert_eq!(
                first["encryption"][field], again["encryption"][field],
                "{field}"
            );
        }
        let sessions: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM upload_sessions WHERE target_source_id = $1")
                .bind(source)
                .fetch_one(worker.worker.state.db.pool())
                .await
                .unwrap();
        assert_eq!(sessions, 1);

        let other_size = reserve(&importer.member, 5).await.unwrap();
        assert_eq!(other_size.status(), StatusCode::CONFLICT);
        let other_account = reserve(&worker.token, 4).await.unwrap();
        assert_eq!(other_account.status(), StatusCode::FORBIDDEN);
        importer.grant("read").await;
        let revoked = reserve(&importer.member, 4).await.unwrap();
        assert_eq!(revoked.status(), StatusCode::FORBIDDEN);
        importer.grant("read_write").await;
        let cancel = importer
            .request(&importer.member, upload, Method::DELETE, &[])
            .await;
        assert_eq!(cancel.status(), StatusCode::NO_CONTENT);
        let cancelled = reserve(&importer.member, 4).await.unwrap();
        assert_eq!(cancelled.status(), StatusCode::CONFLICT);
    }
    let staging = importer.folder.path().join(".prism-tmp");
    assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
    importer.worker.worker.shutdown().await;
}
