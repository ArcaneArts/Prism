//! Shared setup for the identification tests: tiny media files built on the fly, and a worker
//! with one admin, one local source and one Mixed library.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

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
        let base_url = Some(provider_base.unwrap_or("http://127.0.0.1:9").to_string());
        let data_dir = tempfile::tempdir().unwrap();
        let worker = PrismWorkerHandle::start(
            WorkerRuntimeConfig {
                bind_addr: "127.0.0.1:0".parse().unwrap(),
                data_dir: data_dir.path().to_path_buf(),
                database_url: None,
                display_name: "Identification Test".into(),
                musicbrainz_api_base_url: base_url.clone(),
                coverart_api_base_url: base_url.clone(),
                openlibrary_api_base_url: base_url.clone(),
                audnexus_api_base_url: base_url.clone(),
                deezer_api_base_url: Some("http://127.0.0.1:9".into()),
                itunes_api_base_url: Some("http://127.0.0.1:9".into()),
                tvmaze_api_base_url: Some("http://127.0.0.1:9".into()),
                tmdb_api_base_url: Some("http://127.0.0.1:9".into()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        let base = format!("http://{}", worker.local_addr);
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

    pub async fn scan(&self) {
        self.post(
            &format!("/api/v1/admin/sources/{}/scan", self.source.id),
            serde_json::json!({}),
        )
        .await;
    }
}
