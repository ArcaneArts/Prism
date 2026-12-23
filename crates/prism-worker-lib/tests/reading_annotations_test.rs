//! Phase 3 Cycle 5: highlights / bookmarks / notes (EPUB CFI ranges, PDF page rects, audiobook
//! timestamps) with incremental cross-device sync and Markdown export, bookshelves, reading goals,
//! reading sessions and series progress — over real HTTP against a live worker (embedded PG).

use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use prism_core::WorkerRuntimeConfig;
use prism_protocol::annotations_md;
use prism_protocol::{
    AnnotationDto, AnnotationListResponse, AuthResponse, BookshelfDetailResponse, BookshelfDto,
    ReadHomeResponse, ReadingGoalDto, SeriesProgressDto,
};
use prism_worker_lib::PrismWorkerHandle;
use reqwest::Method;
use serde_json::json;
use uuid::Uuid;

fn write_epub(path: &Path, title: &str, series: Option<(&str, f32)>, chapters: &[(&str, &str)]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zw.start_file("mimetype", stored).unwrap();
    zw.write_all(b"application/epub+zip").unwrap();
    zw.start_file("META-INF/container.xml", stored).unwrap();
    zw.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
    let series_meta = series
        .map(|(name, idx)| format!(r#"<meta name="calibre:series" content="{name}"/><meta name="calibre:series_index" content="{idx}"/>"#))
        .unwrap_or_default();
    let manifest: String = (1..=chapters.len())
        .map(|i| {
            format!(r#"<item id="ch{i}" href="ch{i}.xhtml" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    let spine: String = (1..=chapters.len())
        .map(|i| format!(r#"<itemref idref="ch{i}"/>"#))
        .collect();
    zw.start_file("OEBPS/content.opf", stored).unwrap();
    write!(
        zw,
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">urn:prism:{title}</dc:identifier><dc:title>{title}</dc:title><dc:creator>Ada Lovelace</dc:creator><dc:language>en</dc:language>{series_meta}</metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
    )
    .unwrap();
    for (i, (heading, body)) in chapters.iter().enumerate() {
        zw.start_file(format!("OEBPS/ch{}.xhtml", i + 1), stored)
            .unwrap();
        write!(zw, r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{heading}</title></head><body><h1>{heading}</h1><p>{body}</p></body></html>"#).unwrap();
    }
    zw.finish().unwrap();
}

fn write_pdf(path: &Path, title: &str, pages: usize) {
    let mut objs = vec![
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_string(),
        format!(
            "2 0 obj << /Type /Pages /Kids [{}] /Count {pages} >> endobj\n",
            (0..pages)
                .map(|i| format!("{} 0 R", 3 + i * 2))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    ];
    let font = 3 + pages * 2;
    for i in 0..pages {
        let content = format!("BT /F1 18 Tf 72 720 Td ({title} - Page {}) Tj ET", i + 1);
        objs.push(format!(
            "{} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 {font} 0 R >> >> /Contents {} 0 R >> endobj\n",
            3 + i * 2,
            4 + i * 2
        ));
        objs.push(format!(
            "{} 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n",
            4 + i * 2,
            content.len()
        ));
    }
    objs.push(format!(
        "{font} 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n"
    ));
    objs.push(format!(
        "{} 0 obj << /Title ({title}) /Author (Prism Authors) >> endobj\n",
        font + 1
    ));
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
            "trailer << /Size {} /Root 1 0 R /Info {} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1,
            font + 1
        )
        .as_bytes(),
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, pdf).unwrap();
}

fn write_wav(path: &Path, seconds: u32) {
    let rate = 22_050u32;
    let data_len = rate * seconds * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..rate * seconds {
        let s = ((i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 3000.0) as i16;
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(
        &self,
        method: Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> reqwest::Response {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        req.send().await.unwrap()
    }
    async fn ok<T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> T {
        let res = self.call(method, token, path, body).await;
        let status = res.status();
        let text = res.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}: {text}"))
    }
    async fn status(
        &self,
        method: Method,
        token: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> u16 {
        self.call(method, token, path, body).await.status().as_u16()
    }
}

async fn wait_for<T, F, Fut>(what: &str, secs: u64, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn snapshot(root: &Path) -> Vec<(String, u64, u64, i64)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let md = std::fs::metadata(&p).unwrap();
                out.push((
                    p.display().to_string(),
                    md.ino(),
                    md.len(),
                    md.mtime() * 1_000_000_000 + md.mtime_nsec(),
                ));
            }
        }
    }
    out.sort();
    out
}

async fn login(
    api: &Api,
    admin: &str,
    username: &str,
    permissions: Option<&serde_json::Value>,
) -> String {
    let created: serde_json::Value = api
        .ok(Method::POST, admin, "/api/v1/admin/users", Some(json!({"username": username, "display_name": username, "password": format!("{username}-password"), "is_admin": false})))
        .await;
    if let Some(perms) = permissions {
        let st = api
            .status(
                Method::PUT,
                admin,
                &format!(
                    "/api/v1/admin/users/{}/permissions",
                    created["id"].as_str().unwrap()
                ),
                Some(perms.clone()),
            )
            .await;
        assert!((200..300).contains(&st), "permissions: {st}");
    }
    let login: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/login", api.base))
        .json(&json!({"username": username, "password": format!("{username}-password"), "device_id": format!("dev-{username}"), "device_name": "test", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    login.access_token
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn annotations_sync_export_bookshelves_goals_and_series() {
    let media = tempfile::tempdir().unwrap();
    let books = media.path().join("Books");
    write_epub(
        &books.join("Saga One.epub"),
        "Saga One",
        Some(("Prism Saga", 1.0)),
        &[
            (
                "Chapter 1: Ownership",
                "Prism keeps your books encrypted on S3 and readable everywhere.",
            ),
            (
                "Chapter 2: Direct Encryption",
                "Every file uses a unique AES-256-GCM key.",
            ),
        ],
    );
    write_epub(
        &books.join("Saga Two.epub"),
        "Saga Two",
        Some(("Prism Saga", 2.0)),
        &[("Chapter 1", "The sequel.")],
    );
    write_epub(
        &books.join("Saga Three.epub"),
        "Saga Three",
        Some(("Prism Saga", 3.0)),
        &[("Chapter 1", "The finale.")],
    );
    write_pdf(&books.join("Field Guide.pdf"), "Field Guide", 3);
    write_wav(
        &media
            .path()
            .join("Audiobooks")
            .join("The Long Listen")
            .join("01 - Opening.wav"),
        4,
    );
    let before = snapshot(media.path());

    let data_dir = tempfile::tempdir().unwrap();
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Reading Test".into(),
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
        },
        None,
    )
    .await
    .unwrap();
    let api = Api {
        http: reqwest::Client::new(),
        base: format!("http://{}", handle.local_addr),
    };
    let alice: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/bootstrap", api.base))
        .json(&json!({"setup_token": null, "username": "alice", "display_name": "Alice", "password": "alice-password", "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a = alice.access_token.clone();
    let src: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/sources", Some(json!({
            "name": "Shelf", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": media.path().to_str().unwrap(),
            "access_mode": "read_only", "watch_enabled": false
        })))
        .await;
    let lib: serde_json::Value = api
        .ok(Method::POST, &a, "/api/v1/admin/libraries", Some(json!({
            "name": "Reading", "content_type": "mixed", "description": null, "default_upload_source_id": null,
            "default_upload_subpath": null,
            "sources": [{"source_id": src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
        })))
        .await;
    let read_perm = json!({"permissions": [{"library_id": lib["id"], "access_level": "read", "can_delete": false, "can_download": false}]});
    let b = login(&api, &a, "bob", Some(&read_perm)).await;
    let d = login(&api, &a, "dave", None).await;

    let all_books = wait_for("books scanned", 40, || async {
        let home: ReadHomeResponse = api.ok(Method::GET, &a, "/api/v1/read/home", None).await;
        (home.all_books.len() >= 4).then_some(home.all_books)
    })
    .await;
    let id_of = |t: &str| {
        all_books
            .iter()
            .find(|x| x.title == t)
            .unwrap_or_else(|| panic!("{t} in {all_books:?}"))
            .id
    };
    let (one, two, three, guide) = (
        id_of("Saga One"),
        id_of("Saga Two"),
        id_of("Saga Three"),
        id_of("Field Guide"),
    );
    let audiobook = wait_for("audiobook scanned", 30, || async {
        let home: serde_json::Value = api.ok(Method::GET, &a, "/api/v1/listen/home", None).await;
        home["recent_audiobooks"]
            .as_array()
            .and_then(|l| l.first())
            .map(|x| x["id"].as_str().unwrap().parse::<Uuid>().unwrap())
    })
    .await;

    // ---- Create: EPUB ranges (out of reading order), a chapter bookmark, PDF rects, audio note ----
    let anns = format!("/api/v1/items/{one}/annotations");
    // Offline saves survive lost replies. Two simultaneous deliveries must converge
    // on one ID without crossing account, profile or item boundaries.
    let saved_id = Uuid::now_v7();
    let save = json!({
        "client_id": saved_id, "expected_profile_key": alice.user.id,
        "kind": "highlight", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/4!/4/4,/1:0,/1:10)"},
        "chapter_title": "Chapter 2: Direct Encryption", "selected_text": "Every file", "note_markdown": null, "color": "yellow"
    });
    let (ch2, retry): (AnnotationDto, AnnotationDto) = tokio::join!(
        api.ok(Method::POST, &a, &anns, Some(save.clone())),
        api.ok(Method::POST, &a, &anns, Some(save.clone())),
    );
    assert_eq!(ch2.id, retry.id, "a repeated save duplicated the highlight");
    assert_eq!(ch2.id, saved_id);
    assert_eq!(ch2.updated_at, retry.updated_at);
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            &format!("/api/v1/items/{two}/annotations"),
            Some(save.clone())
        )
        .await,
        409
    );
    let mut other = save.clone();
    other
        .as_object_mut()
        .unwrap()
        .remove("expected_profile_key");
    assert_eq!(
        api.status(Method::POST, &b, &anns, Some(other.clone()))
            .await,
        409
    );
    assert_eq!(
        api.status(Method::POST, &d, &anns, Some(other.clone()))
            .await,
        404
    );
    let ch1: AnnotationDto = api
        .ok(Method::POST, &a, &anns, Some(json!({
            "kind": "highlight", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2!/4/4,/1:6,/1:22)"},
            "chapter_title": "Chapter 1: Ownership", "selected_text": "keeps your books", "note_markdown": "Ownership matters.", "color": "green"
        })))
        .await;
    let bookmark: AnnotationDto = api
        .ok(Method::POST, &a, &anns, Some(json!({
            "kind": "bookmark", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2!/4/2/1:0)"},
            "chapter_title": "Chapter 1: Ownership", "selected_text": null, "note_markdown": null, "color": null
        })))
        .await;
    let pdf_hl: AnnotationDto = api
        .ok(Method::POST, &a, &format!("/api/v1/items/{guide}/annotations"), Some(json!({
            "kind": "highlight", "locator": {"type": "pdf_page", "page_number": 2, "rects": [{"x": 0.1, "y": 0.08, "width": 0.5, "height": 0.03}]},
            "chapter_title": null, "selected_text": "Field Guide - Page 2", "note_markdown": null, "color": "blue"
        })))
        .await;
    let audio: AnnotationDto = api
        .ok(Method::POST, &a, &format!("/api/v1/items/{audiobook}/annotations"), Some(json!({
            "kind": "bookmark", "locator": {"type": "audio_time", "position_ms": 2500, "end_position_ms": null},
            "chapter_title": "Opening", "selected_text": null, "note_markdown": "Remember this", "color": null
        })))
        .await;
    assert_eq!(
        audio.locator,
        prism_protocol::AnnotationLocatorDto::AudioTime {
            position_ms: 2500,
            end_position_ms: None
        }
    );
    assert!(
        matches!(pdf_hl.locator, prism_protocol::AnnotationLocatorDto::PdfPage { page_number: 2, ref rects } if rects.len() == 1)
    );

    // ---- Validation ----
    for (item, body) in [
        (
            one,
            json!({"kind": "highlight", "locator": {"type": "epub_cfi", "cfi_range": "not-a-cfi"}}),
        ),
        (
            one,
            json!({"kind": "highlight", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2/4<script>)"}}),
        ),
        (
            one,
            json!({"kind": "bookmark", "locator": {"type": "audio_time", "position_ms": 5}}),
        ),
        (
            audiobook,
            json!({"kind": "highlight", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2!/4/2/1:0)"}}),
        ),
        (
            guide,
            json!({"kind": "highlight", "locator": {"type": "pdf_page", "page_number": 1, "rects": [{"x": 0.9, "y": 0.1, "width": 0.5, "height": 0.1}]}}),
        ),
        (
            guide,
            json!({"kind": "highlight", "locator": {"type": "pdf_page", "page_number": 0, "rects": []}}),
        ),
        (
            audiobook,
            json!({"kind": "bookmark", "locator": {"type": "audio_time", "position_ms": 10, "end_position_ms": 5}}),
        ),
        (
            one,
            json!({"kind": "highlight", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2!/4/2/1:0)"}, "color": "red;background:url(x)"}),
        ),
    ] {
        let st = api
            .status(
                Method::POST,
                &a,
                &format!("/api/v1/items/{item}/annotations"),
                Some(body.clone()),
            )
            .await;
        assert_eq!(st, 400, "{body}");
    }

    // ---- Listing is in reading order, per user, and hidden from users without the library ----
    let listed: AnnotationListResponse = api.ok(Method::GET, &a, &anns, None).await;
    let ids: Vec<Uuid> = listed.annotations.iter().map(|x| x.id).collect();
    assert_eq!(
        ids,
        vec![bookmark.id, ch1.id, ch2.id],
        "CFI reading order (spine /6/2 before /6/4)"
    );
    let as_bob: AnnotationListResponse = api.ok(Method::GET, &b, &anns, None).await;
    assert!(
        as_bob.annotations.is_empty(),
        "annotations are private per user"
    );
    assert_eq!(
        api.status(Method::GET, &d, &anns, None).await,
        404,
        "no library access → item invisible"
    );
    assert_eq!(
        api.status(
            Method::PATCH,
            &b,
            &format!("/api/v1/annotations/{}", ch1.id),
            Some(json!({"note_markdown": "hijack"}))
        )
        .await,
        404
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!("/api/v1/annotations/{}", ch1.id),
            None
        )
        .await,
        404
    );

    // ---- Incremental sync from a second device: edits and tombstones flow through `since` ----
    let cursor = listed.server_time;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let edited: AnnotationDto = api
        .ok(
            Method::PATCH,
            &a,
            &format!("/api/v1/annotations/{}", ch1.id),
            Some(json!({"note_markdown": "Ownership matters.\n\n- local first", "color": "pink"})),
        )
        .await;
    assert_eq!(edited.color.as_deref(), Some("pink"));
    let edit_url = format!("/api/v1/annotations/{}", ch1.id);
    let stale = json!({"note_markdown":"Old draft","expected_updated_at":ch1.updated_at});
    assert_eq!(
        api.status(Method::PATCH, &a, &edit_url, Some(stale)).await,
        409
    );
    let old = ch1
        .updated_at
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("{edit_url}?expected_updated_at={old}"),
            None
        )
        .await,
        409
    );
    let color = json!({"color":"blue","expected_updated_at":ch2.updated_at});
    let recolored: AnnotationDto = api
        .ok(
            Method::PATCH,
            &a,
            &format!("/api/v1/annotations/{}", ch2.id),
            Some(color),
        )
        .await;
    let handled: AnnotationDto = api.ok(Method::POST, &a, &anns, Some(save.clone())).await;
    assert_eq!(handled.color.as_deref(), Some("blue"));
    assert_eq!(handled.updated_at, recolored.updated_at);
    let current = recolored
        .updated_at
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!(
                "/api/v1/annotations/{}?expected_updated_at={current}",
                ch2.id
            ),
            None
        )
        .await,
        204
    );
    // Even a late repeat after deletion returns the tombstone and leaves it deleted.
    let gone: AnnotationDto = api.ok(Method::POST, &a, &anns, Some(save.clone())).await;
    assert_eq!(gone.id, saved_id);
    assert!(gone.deleted_at.is_some());
    let since = cursor.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let delta: AnnotationListResponse = api
        .ok(Method::GET, &a, &format!("{anns}?since={since}"), None)
        .await;
    let changed = delta
        .annotations
        .iter()
        .find(|x| x.id == ch1.id)
        .expect("edit in delta");
    assert_eq!(
        changed.note_markdown.as_deref(),
        Some("Ownership matters.\n\n- local first")
    );
    let tomb = delta
        .annotations
        .iter()
        .find(|x| x.id == ch2.id)
        .expect("tombstone in delta");
    assert!(tomb.deleted_at.is_some());
    assert!(delta.server_time > cursor);
    let full: AnnotationListResponse = api.ok(Method::GET, &a, &anns, None).await;
    assert_eq!(
        full.annotations.len(),
        2,
        "tombstones are excluded from full listings"
    );

    // ---- Markdown export: worker output == shared renderer over the synced list ----
    let res = api
        .call(
            Method::GET,
            &a,
            &format!("/api/v1/items/{one}/annotations/export"),
            None,
        )
        .await;
    assert_eq!(res.status(), 200);
    assert!(res.headers()[reqwest::header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/markdown"));
    assert_eq!(
        res.headers()[reqwest::header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap(),
        "attachment; filename=\"saga-one-annotations.md\""
    );
    let md = res.text().await.unwrap();
    assert_eq!(
        md,
        annotations_md::render_item_markdown(
            "Saga One",
            Some("Ada Lovelace"),
            &full.annotations,
            1
        )
    );
    assert!(
        md.starts_with("# Saga One\n\n_Ada Lovelace · 2 annotations_\n\n## Chapter 1: Ownership\n"),
        "{md}"
    );
    assert!(
        md.contains(
            "> keeps your books\n\nOwnership matters.\n\n- local first\n\n<sub>Highlight · pink · "
        ),
        "{md}"
    );
    let all = api
        .call(Method::GET, &a, "/api/v1/me/annotations/export", None)
        .await
        .text()
        .await
        .unwrap();
    assert!(
        all.starts_with("# Prism annotations\n\n_3 titles · 4 annotations_\n"),
        "{all}"
    );
    for needle in [
        "\n## Saga One\n",
        "\n## Field Guide\n",
        "\n### Page 2\n",
        "\n## The Long Listen\n",
        "Bookmark · 0:00:02",
    ] {
        assert!(all.contains(needle), "missing {needle:?} in {all}");
    }
    let bob_all = api
        .call(Method::GET, &b, "/api/v1/me/annotations/export", None)
        .await
        .text()
        .await
        .unwrap();
    assert!(
        bob_all.starts_with("# Prism annotations\n\n_0 titles · 0 annotations_"),
        "{bob_all}"
    );

    // ---- Bookshelves ----
    let shelf: BookshelfDto = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/bookshelves",
            Some(json!({"name": "Favorites", "description": null})),
        )
        .await;
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/bookshelves",
            Some(json!({"name": "  favorites ", "description": null}))
        )
        .await,
        409
    );
    for item in [one, guide, audiobook] {
        let _: BookshelfDto = api
            .ok(
                Method::POST,
                &a,
                &format!("/api/v1/bookshelves/{}/items", shelf.id),
                Some(json!({"item_id": item})),
            )
            .await;
    }
    let detail: BookshelfDetailResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/bookshelves/{}", shelf.id),
            None,
        )
        .await;
    assert_eq!(
        detail.items.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![one, guide, audiobook]
    );
    assert_eq!(detail.shelf.item_count, 3);
    assert_eq!(
        api.status(
            Method::GET,
            &b,
            &format!("/api/v1/bookshelves/{}", shelf.id),
            None
        )
        .await,
        404,
        "shelves are private"
    );
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            &format!("/api/v1/bookshelves/{}/items", shelf.id),
            Some(json!({"item_id": two}))
        )
        .await,
        404
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("/api/v1/bookshelves/{}/items/{guide}", shelf.id),
            None
        )
        .await,
        204
    );
    let renamed: BookshelfDto = api
        .ok(
            Method::PATCH,
            &a,
            &format!("/api/v1/bookshelves/{}", shelf.id),
            Some(json!({"name": "All-time favorites", "description": "best"})),
        )
        .await;
    assert_eq!(
        (renamed.name.as_str(), renamed.item_count),
        ("All-time favorites", 2)
    );
    let mine: Vec<BookshelfDto> = api.ok(Method::GET, &a, "/api/v1/bookshelves", None).await;
    assert_eq!(mine.len(), 1);
    assert!(api
        .ok::<Vec<BookshelfDto>>(Method::GET, &b, "/api/v1/bookshelves", None)
        .await
        .is_empty());

    // ---- Reading goals driven by reading sessions ----
    for (metric, period, target) in [
        ("books", "year", 3),
        ("pages", "week", 50),
        ("minutes", "day", 30),
    ] {
        let g: ReadingGoalDto = api
            .ok(
                Method::PUT,
                &a,
                "/api/v1/me/reading-goals",
                Some(json!({"metric": metric, "period": period, "target": target})),
            )
            .await;
        assert_eq!(g.current, 0);
    }
    assert_eq!(
        api.status(
            Method::PUT,
            &a,
            "/api/v1/me/reading-goals",
            Some(json!({"metric": "books", "period": "year", "target": 0}))
        )
        .await,
        400
    );
    let session = |pages: i32, ms: i64, completed: bool| json!({"item_id": one, "pages_read": pages, "played_ms": ms, "completed": completed});
    for body in [session(7, 240_000, false), session(5, 360_000, true)] {
        assert_eq!(
            api.status(Method::POST, &a, "/api/v1/me/reading-sessions", Some(body))
                .await,
            204
        );
    }
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/me/reading-sessions",
            Some(session(1, 3_600_000, false))
        )
        .await,
        400
    );
    let goals: Vec<ReadingGoalDto> = api
        .ok(Method::GET, &a, "/api/v1/me/reading-goals", None)
        .await;
    let current = |m: &str| {
        goals
            .iter()
            .find(|g| serde_json::to_value(g.metric).unwrap() == m)
            .unwrap()
            .current
    };
    assert_eq!(
        (current("books"), current("pages"), current("minutes")),
        (1, 12, 10)
    );
    let kids: serde_json::Value = api.ok(Method::POST, &a, "/api/v1/me/profiles",
        Some(json!({"name":"Kids", "is_kids":true, "max_content_rating":"PG", "allow_unrated":true}))).await;
    let _: serde_json::Value = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id":kids["id"]})),
        )
        .await;
    let shelves = "/api/v1/bookshelves";
    assert!(
        api.ok::<Vec<BookshelfDto>>(Method::GET, &a, shelves, None)
            .await
            .is_empty(),
        "Kids inherited the main shelf"
    );
    let main_shelf = format!("{shelves}/{}", shelf.id);
    for (method, path, body) in [
        (Method::GET, main_shelf.clone(), None),
        (
            Method::PATCH,
            main_shelf.clone(),
            Some(json!({"name":"Changed"})),
        ),
        (Method::DELETE, main_shelf.clone(), None),
        (
            Method::POST,
            format!("{main_shelf}/items"),
            Some(json!({"item_id": two})),
        ),
        (Method::DELETE, format!("{main_shelf}/items/{one}"), None),
    ] {
        assert_eq!(api.status(method, &a, &path, body).await, 404, "{path}");
    }
    let child_shelf: BookshelfDto = api
        .ok(
            Method::POST,
            &a,
            shelves,
            Some(json!({"name": "All-time favorites", "description":"Private"})),
        )
        .await;
    let child_path = format!("{shelves}/{}", child_shelf.id);
    for item in [one, two] {
        let _: BookshelfDto = api
            .ok(
                Method::POST,
                &a,
                &format!("{child_path}/items"),
                Some(json!({"item_id": item})),
            )
            .await;
    }
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            shelves,
            Some(json!({"name":"ALL-TIME FAVORITES"}))
        )
        .await,
        409
    );

    let mut late = save.clone();
    late["client_id"] = json!(Uuid::now_v7());
    assert_eq!(
        api.status(Method::POST, &a, &anns, Some(late)).await,
        409,
        "late main save reached the child"
    );
    other["expected_profile_key"] = kids["id"].clone();
    assert_eq!(api.status(Method::POST, &a, &anns, Some(other)).await, 409);
    // This book is visible to both profiles. Notes and tombstones are private.
    for path in [&anns, &format!("{anns}?since={since}")] {
        let listed: AnnotationListResponse = api.ok(Method::GET, &a, path, None).await;
        assert!(
            listed.annotations.is_empty(),
            "Kids inherited {} entries from main",
            listed.annotations.len()
        );
    }
    let private: AnnotationDto = api.ok(Method::POST, &a, &anns, Some(json!({
        "kind": "note", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2!/4/2/1:0)"},
        "note_markdown": "Only this reader"
    }))).await;
    for path in [
        format!("{anns}/export"),
        "/api/v1/me/annotations/export".to_string(),
    ] {
        let text = api
            .call(Method::GET, &a, &path, None)
            .await
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(text.contains("Only this reader"));
        assert!(
            !text.contains("Ownership matters")
                && !text.contains("Field Guide")
                && !text.contains("The Long Listen")
        );
    }
    let main_note = format!("/api/v1/annotations/{}", ch1.id);
    assert_eq!(
        api.status(Method::PATCH, &a, &main_note, Some(json!({"color":"pink"})))
            .await,
        404
    );
    assert_eq!(api.status(Method::DELETE, &a, &main_note, None).await, 404);
    let empty: Vec<ReadingGoalDto> = api
        .ok(Method::GET, &a, "/api/v1/me/reading-goals", None)
        .await;
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/me/reading-sessions",
            Some(session(2, 60_000, false))
        )
        .await,
        204
    );
    let pages: ReadingGoalDto = api
        .ok(
            Method::PUT,
            &a,
            "/api/v1/me/reading-goals",
            Some(json!({"metric":"pages", "period":"week", "target":50})),
        )
        .await;
    let _: serde_json::Value = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id":null,"password":"alice-password"})),
        )
        .await;
    assert_eq!(api.status(Method::GET, &a, &child_path, None).await, 404);
    let own: Vec<BookshelfDto> = api.ok(Method::GET, &a, shelves, None).await;
    assert_eq!(own.len(), 1);
    assert_eq!((own[0].id, own[0].item_count), (shelf.id, 2));
    let private_path = format!("/api/v1/annotations/{}", private.id);
    assert_eq!(
        api.status(
            Method::PATCH,
            &a,
            &private_path,
            Some(json!({"color":"pink"}))
        )
        .await,
        404
    );
    assert_eq!(
        api.status(Method::DELETE, &a, &private_path, None).await,
        404
    );
    let main_again: AnnotationListResponse = api.ok(Method::GET, &a, &anns, None).await;
    assert_eq!(
        main_again
            .annotations
            .iter()
            .map(|n| n.id)
            .collect::<Vec<_>>(),
        [bookmark.id, ch1.id]
    );
    let combined: Vec<ReadingGoalDto> = api
        .ok(Method::GET, &a, "/api/v1/me/reading-goals", None)
        .await;
    assert_eq!(
        combined
            .iter()
            .find(|goal| goal.id == pages.id)
            .unwrap()
            .current,
        14
    );
    assert_eq!(pages.current, 2);
    assert_eq!(empty.len(), 3);
    assert!(empty.iter().all(|goal| goal.current == 0));
    let bob_goals: Vec<ReadingGoalDto> = api
        .ok(Method::GET, &b, "/api/v1/me/reading-goals", None)
        .await;
    assert!(bob_goals.is_empty());
    let goal_id = goals[0].id;
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("/api/v1/me/reading-goals/{goal_id}"),
            None
        )
        .await,
        204
    );
    assert_eq!(
        api.ok::<Vec<ReadingGoalDto>>(Method::GET, &a, "/api/v1/me/reading-goals", None)
            .await
            .len(),
        2
    );

    // ---- Series progress ----
    let progress = |pct: f32, completed: bool| {
        json!({
            "position_ms": 0, "percent_complete": pct, "playback_rate": 1.0, "completed": completed,
            "selected_audio_stream": null, "selected_subtitle_stream": null,
            "ebook_locator": {"cfi": null, "page_number": 1, "total_pages": 2, "scroll_pct": pct}
        })
    };
    assert!((200..300).contains(
        &api.status(
            Method::PUT,
            &a,
            &format!("/api/v1/progress/{one}"),
            Some(progress(1.0, true))
        )
        .await
    ));
    assert!((200..300).contains(
        &api.status(
            Method::PUT,
            &a,
            &format!("/api/v1/progress/{two}"),
            Some(progress(0.3, false))
        )
        .await
    ));
    let series: Vec<SeriesProgressDto> = api
        .ok(Method::GET, &a, "/api/v1/me/series-progress", None)
        .await;
    let saga = series
        .iter()
        .find(|s| s.series_name == "Prism Saga")
        .expect("series");
    assert_eq!(
        (
            saga.kind.as_str(),
            saga.total_items,
            saga.completed_items,
            saga.in_progress_items
        ),
        ("ebook", 3, 1, 1)
    );
    assert_eq!(
        (
            saga.next_item_id,
            saga.next_item_title.as_deref(),
            saga.next_series_index
        ),
        (Some(two), Some("Saga Two"), Some(2.0))
    );
    let bob_series: Vec<SeriesProgressDto> = api
        .ok(Method::GET, &b, "/api/v1/me/series-progress", None)
        .await;
    let bob_saga = bob_series
        .iter()
        .find(|s| s.series_name == "Prism Saga")
        .expect("bob sees the series");
    assert_eq!(
        (bob_saga.completed_items, bob_saga.next_item_id),
        (0, Some(one)),
        "progress is per user"
    );
    assert!(api
        .ok::<Vec<SeriesProgressDto>>(Method::GET, &d, "/api/v1/me/series-progress", None)
        .await
        .is_empty());
    // Knowing a note ID is not enough after the title becomes unavailable.
    let bob_note: AnnotationDto = api.ok(Method::POST, &b, &anns, Some(json!({
        "kind": "bookmark", "locator": {"type": "epub_cfi", "cfi_range": "epubcfi(/6/2!/4/2/1:0)"}
    }))).await;
    let bob: serde_json::Value = api.ok(Method::GET, &b, "/api/v1/auth/me", None).await;
    let grants = format!(
        "/api/v1/admin/users/{}/permissions",
        bob["id"].as_str().unwrap()
    );
    let shared: BookshelfDto = api
        .ok(
            Method::POST,
            &b,
            shelves,
            Some(json!({"name":"Shared books"})),
        )
        .await;
    let bob_shelf = format!("{shelves}/{}", shared.id);
    let _: BookshelfDto = api
        .ok(
            Method::POST,
            &b,
            &format!("{bob_shelf}/items"),
            Some(json!({"item_id":one})),
        )
        .await;
    let path = format!("/api/v1/annotations/{}", bob_note.id);
    assert!((200..300).contains(
        &api.status(Method::PUT, &a, &grants, Some(json!({"permissions":[]})))
            .await
    ));
    assert_eq!(
        api.status(
            Method::PATCH,
            &b,
            &path,
            Some(json!({"note_markdown":"lost"}))
        )
        .await,
        404
    );
    assert_eq!(api.status(Method::DELETE, &b, &path, None).await, 404);
    let revoked: BookshelfDetailResponse = api.ok(Method::GET, &b, &bob_shelf, None).await;
    assert_eq!(revoked.shelf.item_count, 0);
    assert!(revoked.items.is_empty());
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!("{bob_shelf}/items/{one}"),
            None
        )
        .await,
        404
    );
    assert!((200..300).contains(&api.status(Method::PUT, &a, &grants, Some(read_perm)).await));
    let restored: BookshelfDetailResponse = api.ok(Method::GET, &b, &bob_shelf, None).await;
    assert_eq!(restored.shelf.item_count, 1);
    assert_eq!(restored.items[0].id, one);
    let recovered: AnnotationListResponse = api.ok(Method::GET, &b, &anns, None).await;
    assert_eq!(recovered.annotations.len(), 1);
    assert_eq!(recovered.annotations[0].id, bob_note.id);
    assert_eq!(recovered.annotations[0].note_markdown, None);
    // Rating limits apply before computing counts and choosing the next volume.
    let pool = handle.state.db.pool();
    sqlx::query("UPDATE audiobook_details SET series_name = 'Audio Only', series_index = 1 WHERE item_id = $1")
        .bind(audiobook).execute(pool).await.unwrap();
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = ANY($1)")
        .bind([one, three, audiobook].as_slice())
        .execute(pool)
        .await
        .unwrap();
    let series_path = "/api/v1/me/series-progress";
    let unrestricted: Vec<SeriesProgressDto> = api.ok(Method::GET, &a, series_path, None).await;
    assert!(unrestricted
        .iter()
        .any(|s| s.next_item_id == Some(audiobook)));
    assert!(unrestricted
        .iter()
        .any(|s| s.total_items == 3 && s.completed_items == 1));
    let _: serde_json::Value = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id":kids["id"]})),
        )
        .await;
    let child_shelves: Vec<BookshelfDto> = api.ok(Method::GET, &a, shelves, None).await;
    assert_eq!(child_shelves.len(), 1);
    assert_eq!(
        (child_shelves[0].id, child_shelves[0].item_count),
        (child_shelf.id, 1)
    );
    let detail: BookshelfDetailResponse = api.ok(Method::GET, &a, &child_path, None).await;
    assert_eq!(detail.shelf.item_count, 1);
    assert_eq!(detail.items.iter().map(|x| x.id).collect::<Vec<_>>(), [two]);
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("{child_path}/items/{one}"),
            None
        )
        .await,
        404
    );
    let changed: BookshelfDto = api
        .ok(
            Method::PATCH,
            &a,
            &child_path,
            Some(json!({"name":"Read soon"})),
        )
        .await;
    assert_eq!(changed.item_count, 1);
    let limited: Vec<SeriesProgressDto> = api.ok(Method::GET, &a, series_path, None).await;
    assert_eq!(
        limited.len(),
        1,
        "hidden audiobook series leaked: {limited:?}"
    );
    let visible = &limited[0];
    assert_eq!(
        (
            visible.total_items,
            visible.completed_items,
            visible.in_progress_items
        ),
        (1, 0, 0)
    );
    assert_eq!(
        (
            visible.next_item_id,
            visible.next_item_title.as_deref(),
            visible.next_series_index
        ),
        (Some(two), Some("Saga Two"), Some(2.0))
    );
    assert_eq!(
        api.status(Method::DELETE, &a, &private_path, None).await,
        404
    );
    sqlx::query("UPDATE media_items SET content_rating = 'PG' WHERE id = $1")
        .bind(audiobook)
        .execute(pool)
        .await
        .unwrap();
    let allowed: Vec<SeriesProgressDto> = api.ok(Method::GET, &a, series_path, None).await;
    assert!(allowed
        .iter()
        .any(|s| s.kind == "audiobook" && s.next_item_id == Some(audiobook)));

    assert_eq!(
        before,
        snapshot(media.path()),
        "reading features must not modify sources"
    );
    handle.shutdown().await;
}
