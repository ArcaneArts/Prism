//! Shared setup for the identification tests: tiny media files built on the fly, and a worker
//! with one admin, one local source and one Mixed library.
#![allow(dead_code)]

pub mod catalog;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use prism_core::{AccessMode, ContentType, DriverKind, S3FilenameMode, WorkerRuntimeConfig};
use prism_protocol::{
    AuthResponse, BootstrapRequest, CreateLibraryRequest, CreateSourceRequest, LibraryDto,
    LibrarySourceAttachmentDto, SourceDto,
};
use prism_worker_lib::PrismWorkerHandle;

/// A one-page PDF drawing `lines` as `(font size, text)` top to bottom, with an Info dictionary
/// holding `info` (e.g. `("Title", "Dune")`) when it is not empty.
pub fn write_pdf(path: &Path, lines: &[(u32, &str)], info: &[(&str, &str)]) {
    let mut content = String::from("BT ");
    let mut y = 740;
    for (size, text) in lines {
        content.push_str(&format!("/F1 {size} Tf 1 0 0 1 72 {y} Tm ({text}) Tj "));
        y -= size * 2;
    }
    content.push_str("ET");
    let mut objs = vec![
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_string(),
        "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n".to_string(),
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >> endobj\n".to_string(),
        format!("4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n", content.len()),
        "5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj\n".to_string(),
    ];
    let info_ref = if info.is_empty() {
        String::new()
    } else {
        let entries: String = info.iter().map(|(k, v)| format!("/{k} ({v}) ")).collect();
        objs.push(format!("6 0 obj << {entries}>> endobj\n"));
        " /Info 6 0 R".to_string()
    };
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for o in &objs {
        offsets.push(pdf.len());
        pdf.extend_from_slice(o.as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer << /Size {} /Root 1 0 R{info_ref} >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    std::fs::write(path, pdf).unwrap();
}

/// A one-second silent MP3 carrying exactly `tags` (none at all when empty).
pub fn write_mp3(path: &Path, tags: &[(&str, &str)]) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=44100:cl=mono",
        "-t",
        "1",
        "-map_metadata",
        "-1",
    ]);
    if tags.is_empty() {
        cmd.args(["-id3v2_version", "0", "-write_xing", "0"]);
    }
    for (k, v) in tags {
        cmd.arg("-metadata").arg(format!("{k}={v}"));
    }
    let status = cmd.arg(path).status().expect("run ffmpeg");
    assert!(status.success());
}

pub async fn get<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: String,
    token: &str,
) -> T {
    let resp = http.get(&url).bearer_auth(token).send().await.unwrap();
    let status = resp.status();
    let body = resp.text().await.unwrap();
    assert!(status.is_success(), "GET {url}: {status} {body}");
    serde_json::from_str(&body).unwrap()
}

/// A running worker with an admin, a read-only local source over `media` and a Mixed library.
pub struct Harness {
    pub worker: PrismWorkerHandle,
    pub base: String,
    pub http: reqwest::Client,
    pub token: String,
    pub source: SourceDto,
    pub library: LibraryDto,
    _data_dir: tempfile::TempDir,
}

impl Harness {
    /// Metadata providers point at `provider_base` (a mock server), or nowhere when `None`.
    pub async fn start(media: &Path, provider_base: Option<&str>) -> Self {
        Self::start_with(media, Self::provider_config(provider_base)).await
    }

    pub fn provider_config(provider_base: Option<&str>) -> WorkerRuntimeConfig {
        let base_url = Some(provider_base.unwrap_or("http://127.0.0.1:9").to_string());
        WorkerRuntimeConfig {
            musicbrainz_api_base_url: base_url.clone(),
            coverart_api_base_url: base_url.clone(),
            openlibrary_api_base_url: base_url.clone(),
            audnexus_api_base_url: base_url.clone(),
            audible_api_base_url: base_url.clone(),
            lrclib_api_base_url: base_url.clone(),
            deezer_api_base_url: Some("http://127.0.0.1:9".into()),
            itunes_api_base_url: Some("http://127.0.0.1:9".into()),
            tvmaze_api_base_url: Some("http://127.0.0.1:9".into()),
            tmdb_api_base_url: Some("http://127.0.0.1:9".into()),
            ..Default::default()
        }
    }

    /// Like [`Harness::start`], with the provider settings of `config` (its address, data dir,
    /// database and display name are filled in here).
    pub async fn start_with(media: &Path, config: WorkerRuntimeConfig) -> Self {
        let data_dir = tempfile::tempdir().unwrap();
        let worker = PrismWorkerHandle::start(
            WorkerRuntimeConfig {
                bind_addr: "127.0.0.1:0".parse().unwrap(),
                data_dir: data_dir.path().to_path_buf(),
                database_url: None,
                display_name: "Identification Test".into(),
                ..config
            },
            None,
        )
        .await
        .unwrap();
        let base = format!("http://{}", worker.local_addr);
        let http = reqwest::Client::new();
        let bootstrap = http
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
            .unwrap();
        let status = bootstrap.status();
        if !status.is_success() {
            let error = bootstrap.json::<prism_protocol::ApiErrorResponse>().await;
            panic!("POST /api/v1/auth/bootstrap: {status} {error:?}");
        }
        let admin: AuthResponse = bootstrap.json().await.unwrap();
        let token = admin.access_token;
        let source: SourceDto = http
            .post(format!("{base}/api/v1/admin/sources"))
            .bearer_auth(&token)
            .json(&CreateSourceRequest {
                name: "Local".into(),
                driver_kind: DriverKind::LocalFs,
                storage_connection_id: None,
                encrypt_s3: Some(false),
                s3_filename_mode: Some(S3FilenameMode::Plaintext),
                root_path_or_prefix: media.to_string_lossy().to_string(),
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
        let library: LibraryDto = http
            .post(format!("{base}/api/v1/admin/libraries"))
            .bearer_auth(&token)
            .json(&CreateLibraryRequest {
                name: "Everything".into(),
                content_type: ContentType::Mixed,
                description: None,
                default_upload_source_id: None,
                default_upload_subpath: None,
                sources: vec![LibrarySourceAttachmentDto {
                    source_id: source.id,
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
        Self {
            worker,
            base,
            http,
            token,
            source,
            library,
            _data_dir: data_dir,
        }
    }

    pub async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> T {
        get(&self.http, format!("{}{path}", self.base), &self.token).await
    }

    pub async fn post(&self, path: &str, body: serde_json::Value) -> serde_json::Value {
        self.http
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap_or(serde_json::Value::Null)
    }

    pub async fn put(&self, path: &str, body: serde_json::Value) -> serde_json::Value {
        let resp = self
            .http
            .put(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = resp.status();
        let text = resp.text().await.unwrap();
        assert!(status.is_success(), "PUT {path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
    }

    /// Attaching the source queues a scan. A manual scan can finish before that job even starts.
    pub async fn wait_for_initial_scan(&self) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_type = 'scan_source'
                 AND payload->>'source_id' = $1 AND state = 'succeeded')",
            )
            .bind(self.source.id.to_string())
            .fetch_one(self.worker.state.db.pool())
            .await
            .unwrap()
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("source attachment scan did not finish");
    }

    pub async fn scan(&self) {
        self.post(
            &format!("/api/v1/admin/sources/{}/scan", self.source.id),
            serde_json::json!({}),
        )
        .await;
    }
}

pub async fn probe_counts(worker: &Harness) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(*) FILTER (WHERE state = 'succeeded'), count(*) FILTER (WHERE state <> 'succeeded')
         FROM jobs WHERE job_type = 'probe_object'",
    )
    .fetch_one(worker.worker.state.db.pool())
    .await
    .unwrap()
}

/// Filing makes items visible before their probes finish. Wait for the jobs themselves
/// before checking Pending or simulating a failure that the next scan must retry.
pub async fn wait_for_probes(worker: &Harness, expected: i64) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while probe_counts(worker).await != (expected, 0) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("probes did not settle");
}

/// Follow the queue behind this transaction. A second writer can be blocked by
/// the first one rather than directly by the barrier. Ignore unrelated locks.
pub async fn wait_for_blocked_writers(pool: &sqlx::PgPool, blocker: i32, count: i64) {
    let mut waiting = 0;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            waiting = sqlx::query_scalar(
                "WITH RECURSIVE activity AS MATERIALIZED (
                     SELECT pid, pg_blocking_pids(pid) AS blockers FROM pg_stat_activity
                     WHERE datname = current_database()
                 ), queue(pid) AS (
                     SELECT $1::int
                     UNION
                     SELECT a.pid FROM activity a JOIN queue q ON q.pid = ANY(a.blockers)
                 )
                 SELECT count(*) FROM queue WHERE pid <> $1",
            )
            .bind(blocker)
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {count} writers behind backend {blocker}, saw {waiting}"));
}

pub async fn race_requests(
    pool: &sqlx::PgPool,
    mut barrier: sqlx::Transaction<'_, sqlx::Postgres>,
    first: reqwest::RequestBuilder,
    second: reqwest::RequestBuilder,
) -> (reqwest::Response, reqwest::Response) {
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    let following = async {
        wait_for_blocked_writers(pool, blocker, 1).await;
        let release = async {
            wait_for_blocked_writers(pool, blocker, 2).await;
            barrier.commit().await.unwrap();
        };
        let (response, ()) = tokio::join!(second.send(), release);
        response.unwrap()
    };
    let (first, second) = tokio::join!(first.send(), following);
    (first.unwrap(), second)
}

pub async fn attach_upload_source(
    http: &reqwest::Client,
    base: &str,
    token: &str,
    library: &LibraryDto,
    source_id: uuid::Uuid,
) {
    let mut sources = library.sources.clone();
    sources.push(LibrarySourceAttachmentDto {
        source_id,
        priority: sources.len() as i32,
        include_globs: vec![],
        exclude_globs: vec![],
        allow_uploads: true,
    });
    http.put(format!("{base}/api/v1/admin/libraries/{}/sources", library.id))
        .bearer_auth(token)
        .json(&prism_protocol::UpdateLibrarySourcesRequest { sources })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

pub async fn encrypted_minio_source(
    harness: &Harness,
    endpoint: &str,
    bucket_prefix: &str,
    prefix: &str,
) -> serde_json::Value {
    let source = unattached_minio_source(harness, endpoint, bucket_prefix, prefix).await;
    attach_upload_source(
        &harness.http,
        &harness.base,
        &harness.token,
        &harness.library,
        serde_json::from_value(source["id"].clone()).unwrap(),
    )
    .await;
    source
}

/// An encrypted S3 source on a fresh MinIO bucket (`<bucket_prefix>-<id>`) under `prefix`.
/// Credentials come from `PRISM_TEST_MINIO_ACCESS_KEY` / `PRISM_TEST_MINIO_SECRET_KEY`.
pub async fn unattached_minio_source(
    h: &Harness,
    endpoint: &str,
    bucket_prefix: &str,
    prefix: &str,
) -> serde_json::Value {
    let access =
        std::env::var("PRISM_TEST_MINIO_ACCESS_KEY").unwrap_or_else(|_| "minioadmin".into());
    let secret =
        std::env::var("PRISM_TEST_MINIO_SECRET_KEY").unwrap_or_else(|_| "minioadmin".into());
    let bucket = format!("{bucket_prefix}-{}", prism_core::new_id());
    prism_storage::S3Driver::new(prism_storage::S3Config {
        endpoint_url: Some(endpoint.to_string()),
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
    let conn = h
        .post(
            "/api/v1/admin/storage-connections",
            serde_json::json!({
                "name": "MinIO", "endpoint_url": endpoint, "region": "us-east-1", "bucket": bucket,
                "access_key_id": access, "secret_access_key": secret, "path_style": true,
                "presign_public_endpoint_url": null
            }),
        )
        .await;
    h.post(
        "/api/v1/admin/sources",
        serde_json::json!({
            "name": "Encrypted S3", "driver_kind": "s3", "storage_connection_id": conn["id"],
            "encrypt_s3": true, "s3_filename_mode": null, "root_path_or_prefix": prefix,
            "access_mode": "read_write", "watch_enabled": false
        }),
    )
    .await
}

/// Uploads `bytes` encrypted into a MinIO-backed source of the harness library, as the web
/// importer does (encrypt in the client, PUT to a presigned part URL, complete).
pub async fn upload_encrypted(h: &Harness, src_id: &serde_json::Value, name: &str, bytes: &[u8]) {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use prism_crypto::{encrypt_all, PrismCryptFileKey};

    let up = h
        .post(
            "/api/v1/uploads",
            serde_json::json!({
                "target_library_id": h.library.id, "target_source_id": src_id,
                "relative_path": name, "plaintext_size_bytes": bytes.len(),
                "chunk_size_bytes": null, "conflict_policy": null, "pre_identified": null
            }),
        )
        .await;
    let enc = &up["encryption"];
    let fk = PrismCryptFileKey::from_parts(
        STANDARD
            .decode(enc["file_key_b64"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        STANDARD
            .decode(enc["file_salt_b64"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        enc["chunk_size_bytes"].as_u64().unwrap() as u32,
    )
    .unwrap();
    let upload_id = up["upload_id"].as_str().unwrap();
    let presign: serde_json::Value = h
        .get(&format!("/api/v1/uploads/{upload_id}/parts/1/presign"))
        .await;
    let put = reqwest::Client::new()
        .put(presign["url"].as_str().unwrap())
        .body(encrypt_all(&fk, bytes).unwrap())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag = put.headers()["etag"]
        .to_str()
        .unwrap()
        .trim_matches('"')
        .to_string();
    h.post(
        &format!("/api/v1/uploads/{upload_id}/complete"),
        serde_json::json!({"parts": [{"part_number": 1, "etag": etag}], "expected_blake3": null}),
    )
    .await;
}
