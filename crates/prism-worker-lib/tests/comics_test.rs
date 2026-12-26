//! Comics end to end on the worker: CBZ, a real RAR5 CBR and a zip named .cbr are scanned into
//! Read with their pages, the manifest says how to read each (CBZ by range in the client, CBR
//! from the worker), worker pages match the archive byte for byte, progress comes back as the
//! saved page, and with MinIO an encrypted S3 CBR is extracted on the worker while an encrypted
//! CBZ is handed to the client as a direct S3 session.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::Harness;
use prism_crypto::{decrypt_all, encrypt_all, PrismCryptFileKey};
use prism_media::comic::read_entry;
use prism_media::ArchiveFormat;
use prism_protocol::{
    ComicArchiveFormat, ComicManifestResponse, MediaItemSummaryDto, ReadingDirection,
};
use serde_json::{json, Value};

fn make_fixtures(dir: &Path) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/generate_comic_fixtures.py");
    assert!(Command::new("python3")
        .arg(script)
        .arg(dir)
        .status()
        .unwrap()
        .success());
    let pages = tempfile::tempdir().unwrap();
    for i in [1, 2, 10] {
        let name = format!("page{i}.png");
        let page = read_entry(
            &dir.join("Starfall Rangers 001.cbz"),
            ArchiveFormat::Zip,
            &name,
        )
        .unwrap();
        std::fs::write(pages.path().join(name), page).unwrap();
    }
    sevenz_rust2::compress_to_path(pages.path(), dir.join("Tide Pool 003.cb7")).unwrap();
}

async fn wait_items(h: &Harness, titles: &[&str]) -> Vec<MediaItemSummaryDto> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let items: Vec<MediaItemSummaryDto> = h
            .get(&format!("/api/v1/libraries/{}/items", h.library.id))
            .await;
        let found: Vec<MediaItemSummaryDto> = titles
            .iter()
            .filter_map(|t| items.iter().find(|i| i.title == *t).cloned())
            .collect();
        if found.len() == titles.len() {
            return found;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "never filed: {titles:?}; have {:?}",
            items.iter().map(|i| &i.title).collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn format_of(h: &Harness, item: &MediaItemSummaryDto) -> Option<String> {
    let d: prism_protocol::MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", item.id)).await;
    d.summary.ebook_format
}

async fn page_bytes(
    h: &Harness,
    m: &ComicManifestResponse,
    index: usize,
) -> (u16, String, Vec<u8>) {
    let url = m.page_url_template.replace("{index}", &index.to_string());
    let resp = h
        .http
        .get(format!("{}{url}", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    (status, ctype, resp.bytes().await.unwrap().to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn comics_scan_into_read_and_serve_pages() {
    let media = tempfile::tempdir().unwrap();
    let comics = media.path().join("Comics");
    make_fixtures(&comics);
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let found = wait_items(
        &h,
        &[
            "Starfall Rangers #1: First Light",
            "Moon Garden #1: Seeds",
            "Starfall Rangers #2",
        ],
    )
    .await;
    let (cbz, cbr, fake) = (&found[0], &found[1], &found[2]);
    assert_eq!(format_of(&h, cbz).await.as_deref(), Some("cbz"));
    assert_eq!(format_of(&h, cbr).await.as_deref(), Some("cbr"));
    assert_eq!(
        format_of(&h, fake).await.as_deref(),
        Some("cbz"),
        "a zip named .cbr is a CBZ"
    );
    assert!(
        cbz.poster_artifact_id.is_some(),
        "the cover becomes the poster"
    );

    // CBZ: read by range in the client; pages in natural order with the double page marked.
    let m: ComicManifestResponse = h.get(&format!("/api/v1/items/{}/comic", cbz.id)).await;
    assert_eq!(m.format, ComicArchiveFormat::Zip);
    assert_eq!(m.delivery, "client_ranged");
    assert_eq!(m.reading_direction, ReadingDirection::Ltr);
    assert_eq!(m.pages.len(), 11);
    assert_eq!(m.pages[9].name, "page10.png");
    assert!(m.pages[5].double_page && !m.pages[4].double_page);
    assert!(m.pages[0].is_cover);
    assert_eq!(m.progress_page, None);
    // The client's ranged reads go through the ordinary stream route for local files.
    let ranged = h
        .http
        .get(format!("{}/api/v1/stream/{}", h.base, m.media_file_id))
        .bearer_auth(&h.token)
        .header("Range", "bytes=-22")
        .send()
        .await
        .unwrap();
    assert_eq!(ranged.status().as_u16(), 206);
    let eocd = ranged.bytes().await.unwrap();
    assert_eq!(
        &eocd[..4],
        b"PK\x05\x06",
        "the last 22 bytes are the zip's end record"
    );
    // Worker pages work for CBZ too (native clients).
    let (status, ctype, png) = page_bytes(&h, &m, 9).await;
    assert_eq!((status, ctype.as_str()), (200, "image/png"));
    assert_eq!(
        png,
        read_entry(
            &comics.join("Starfall Rangers 001.cbz"),
            ArchiveFormat::Zip,
            "page10.png"
        )
        .unwrap()
    );
    assert_eq!(page_bytes(&h, &m, 11).await.0, 404);

    // CBR: right to left, pages from the worker, byte for byte.
    let m: ComicManifestResponse = h.get(&format!("/api/v1/items/{}/comic", cbr.id)).await;
    assert_eq!(m.format, ComicArchiveFormat::Rar);
    assert_eq!(m.delivery, "worker");
    assert_eq!(m.reading_direction, ReadingDirection::Rtl);
    assert_eq!(m.pages.len(), 6);
    let rar = comics.join("Moon Garden v01.cbr");
    for (i, p) in m.pages.iter().enumerate() {
        let (status, _, bytes) = page_bytes(&h, &m, i).await;
        assert_eq!(status, 200);
        assert_eq!(
            bytes,
            read_entry(&rar, ArchiveFormat::Rar, &p.name).unwrap(),
            "page {i}"
        );
    }
    let cache = h.worker.state.config.data_dir.join("tmp/comics");
    // One extraction per file read through the worker (the CBZ page above, and this CBR).
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 2);

    check_download(&h, &m, &rar, true).await;
    let tide = wait_items(&h, &["Tide Pool #3"]).await;
    let seven = h.get(&format!("/api/v1/items/{}/comic", tide[0].id)).await;
    check_download(&h, &seven, &comics.join("Tide Pool 003.cb7"), false).await;

    // Progress: page 4 (1-based) comes back as index 3.
    let resp = h
        .http
        .put(format!("{}/api/v1/progress/{}", h.base, cbr.id))
        .bearer_auth(&h.token)
        .json(&json!({"position_ms": 0, "percent_complete": 0.66, "playback_rate": 1.0, "completed": false,
                      "selected_audio_stream": null, "selected_subtitle_stream": null,
                      "ebook_locator": {"cfi": null, "page_number": 4, "total_pages": 6, "scroll_pct": 0.66}}))
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success());
    let m: ComicManifestResponse = h.get(&format!("/api/v1/items/{}/comic", cbr.id)).await;
    assert_eq!(m.progress_page, Some(3));

    // Not a comic: 404.
    let none = h
        .http
        .get(format!(
            "{}/api/v1/items/{}/comic",
            h.base,
            uuid::Uuid::now_v7()
        ))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(none.status().as_u16(), 404);

    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_s3_comics() {
    let Ok(minio) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted S3 comics");
        return;
    };
    let fixtures = tempfile::tempdir().unwrap();
    make_fixtures(fixtures.path());
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    encrypted_s3(&h, &minio, fixtures.path()).await;
    h.worker.shutdown().await;
}

/// Uploads `bytes` encrypted into a MinIO-backed source of the harness library; returns the item.
async fn upload_encrypted(h: &Harness, src_id: &Value, name: &str, bytes: &[u8]) -> String {
    let up = h
        .post(
            "/api/v1/uploads",
            json!({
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
    let presign: Value = h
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
    let done = h
        .post(
            &format!("/api/v1/uploads/{upload_id}/complete"),
            json!({
                "parts": [{"part_number": 1, "etag": etag}], "expected_blake3": null
            }),
        )
        .await;
    done["item_ids"][0].as_str().unwrap().to_string()
}

async fn encrypted_s3(h: &Harness, minio: &str, comics: &Path) {
    let src = common::encrypted_minio_source(h, minio, "prism-comics", "comics").await;
    let rar_bytes = std::fs::read(comics.join("Moon Garden v01.cbr")).unwrap();
    let cbz_bytes = std::fs::read(comics.join("Starfall Rangers 001.cbz")).unwrap();
    let untagged = comics.join("Starfall Rangers 002.cbr");
    let uploaded = upload_encrypted(
        h,
        &src["id"],
        "Comics/Cloud Atlas 012 (of 18) (2022) (Digital).cbr",
        &std::fs::read(&untagged).unwrap(),
    )
    .await;
    upload_encrypted(h, &src["id"], "Vault Garden v02.cbr", &rar_bytes).await;
    upload_encrypted(h, &src["id"], "Vault Rangers 009.cbz", &cbz_bytes).await;
    // The probe reads each file (decrypting it on the worker) and files it from its ComicInfo.
    let found = wait_items(
        h,
        &["Moon Garden #1: Seeds", "Starfall Rangers #1: First Light"],
    )
    .await;
    let (enc_cbr, enc_cbz) = (&found[0], &found[1]);
    for item in [enc_cbr, enc_cbz] {
        let detail: Value = h.get(&format!("/api/v1/items/{}", item.id)).await;
        assert_eq!(detail["files"][0]["is_encrypted_s3"], true, "{detail}");
    }
    assert_eq!(format_of(h, enc_cbr).await.as_deref(), Some("cbr"));

    let detail = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let item: prism_protocol::MediaItemDetailDto =
                h.get(&format!("/api/v1/items/{uploaded}")).await;
            if item.ebook_meta.is_some() {
                break item;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("untagged comic never filed");
    assert_eq!(detail.summary.title, "Cloud Atlas #12");
    assert!(detail.summary.poster_artifact_id.is_some());
    let meta = detail.ebook_meta.unwrap();
    assert_eq!(meta.series_name.as_deref(), Some("Cloud Atlas"));
    assert_eq!(meta.series_index, Some(12.0));
    let manifest: ComicManifestResponse = h.get(&format!("/api/v1/items/{uploaded}/comic")).await;
    assert_eq!(manifest.delivery, "client_ranged");
    assert_eq!(manifest.format, ComicArchiveFormat::Zip);
    assert_eq!(manifest.pages.len(), 4);
    let (status, _, bytes) = page_bytes(h, &manifest, 1).await;
    assert_eq!(status, 200);
    assert_eq!(
        bytes,
        read_entry(&untagged, ArchiveFormat::Zip, "Starfall Rangers 002/2.png").unwrap()
    );

    // CBR on encrypted S3: the documented exception, extracted (and decrypted) on the worker.
    let m: ComicManifestResponse = h.get(&format!("/api/v1/items/{}/comic", enc_cbr.id)).await;
    assert_eq!(m.delivery, "worker");
    let (status, _, bytes) = page_bytes(h, &m, 2).await;
    assert_eq!(status, 200);
    assert_eq!(
        bytes,
        read_entry(
            &comics.join("Moon Garden v01.cbr"),
            ArchiveFormat::Rar,
            "mg_3.png"
        )
        .unwrap()
    );

    check_download(h, &m, &comics.join("Moon Garden v01.cbr"), false).await;
    let path = comics.join("Tide Pool 003.cb7");
    upload_encrypted(
        h,
        &src["id"],
        "Tide Pool 003.cb7",
        &std::fs::read(&path).unwrap(),
    )
    .await;
    let tide = wait_items(h, &["Tide Pool #3"]).await;
    let seven = h.get(&format!("/api/v1/items/{}/comic", tide[0].id)).await;
    check_download(h, &seven, &path, true).await;

    // CBZ on encrypted S3: the client gets a direct, encrypted S3 session and reads pages itself.
    let m: ComicManifestResponse = h.get(&format!("/api/v1/items/{}/comic", enc_cbz.id)).await;
    assert_eq!(m.delivery, "client_ranged");
    let s = h
        .post(
            "/api/v1/playback/session",
            json!({
                "item_id": enc_cbz.id, "media_file_id": null, "start_position_ms": null,
                "audio_stream_index": null, "subtitle_stream_index": null,
                "capabilities": {"video_codecs": [], "audio_codecs": [], "containers": ["cbz"],
                                 "supports_s3_direct_decrypt": true, "max_bitrate_bps": null}
            }),
        )
        .await;
    assert_eq!(s["delivery"], "s3_direct", "{s}");
    assert!(s["decryption"]["file_key_b64"].is_string());
    assert_eq!(
        s["decryption"]["plaintext_size_bytes"].as_u64(),
        Some(cbz_bytes.len() as u64)
    );
}

/// Plan one book, continue a sealed download with a fresh grant and read the device's ZIP.
async fn check_download(h: &Harness, comic: &ComicManifestResponse, original: &Path, legacy: bool) {
    let id = comic.item_id;
    let file = comic.media_file_id;
    let shelf = h.post("/api/v1/bookshelves", json!({"name": id})).await;
    h.post(
        &format!(
            "/api/v1/bookshelves/{}/items",
            shelf["id"].as_str().unwrap()
        ),
        json!({"item_id": id}),
    )
    .await;
    let device = format!("/api/v1/offline/devices/{id}");
    let plan = format!("/api/v1/offline/plan?device_id={id}");
    let registration = |budget: Option<u64>| json!({"device_name": "Tablet", "platform": "ios", "budget_bytes": budget});
    h.put(&device, registration(None)).await;
    h.post(
        &format!("{device}/rules"),
        json!({"kind":"bookshelf","target_id":shelf["id"]}),
    )
    .await;
    let planned: Value = h.get(&plan).await;
    assert_eq!(
        planned["files"][0]["media_file_id"],
        json!(file),
        "{planned}"
    );
    assert_eq!(planned["files"][0]["content_type"], "cbz");
    let size = planned["total_bytes"].as_u64().unwrap();
    assert_eq!(planned["files"][0]["size_bytes"], size);
    if legacy {
        // Simulate an installation upgraded without rescanning its library.
        sqlx::query(
            "UPDATE ebook_details SET comic_pages =
            (SELECT jsonb_agg(page - 'size' ORDER BY i)
             FROM jsonb_array_elements(comic_pages) WITH ORDINALITY AS p(page,i))
             WHERE item_id = $1",
        )
        .bind(id)
        .execute(h.worker.state.db.pool())
        .await
        .unwrap();
    }
    h.put(&device, registration(Some(size - 1))).await;
    let small: Value = h.get(&plan).await;
    assert_eq!(small["skipped"][0]["reason"], "budget", "{small}");
    h.put(&device, registration(Some(size))).await;
    let exact: Value = h.get(&plan).await;
    assert_eq!(exact["files"], planned["files"]);

    let url = format!("{device}/download");
    let grant = || h.post(&url, json!({"item_id":id,"media_file_id":file}));
    let first = grant().await;
    assert_eq!(first["delivery"], "worker_stream");
    let params = &first["decryption"];
    assert_eq!(params["plaintext_size_bytes"], size);
    let second = grant().await;
    assert_eq!(&second["decryption"], params);
    let mut sealed = Vec::new();
    for (link, range) in [(&first, "bytes=0-99"), (&second, "bytes=100-")] {
        let reply = h
            .http
            .get(link["stream_url"].as_str().unwrap())
            .header("Range", range)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 206);
        sealed.extend_from_slice(&reply.bytes().await.unwrap());
    }
    let decode = |field: &str| {
        STANDARD
            .decode(params[field].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap()
    };
    let key = PrismCryptFileKey::from_parts(
        decode("file_key_b64"),
        decode("file_salt_b64"),
        params["chunk_size_bytes"].as_u64().unwrap() as u32,
    )
    .unwrap();
    let bytes = decrypt_all(&key, &sealed).unwrap();
    assert_eq!(bytes.len() as u64, size);
    let output = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(output.path(), bytes).unwrap();
    let format = prism_media::comic::sniff_file(original).unwrap();
    for page in &comic.pages {
        let image = read_entry(original, format, &page.name).unwrap();
        assert_eq!(page.size_bytes, Some(image.len() as i64));
        assert_eq!(
            read_entry(output.path(), ArchiveFormat::Zip, &page.name).unwrap(),
            image
        );
    }
}
