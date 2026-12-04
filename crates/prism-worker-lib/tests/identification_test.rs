//! End-to-end identification of owned files whose metadata is missing or useless: untagged music
//! named `Artist - Title`, and PDFs named by an export id.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use prism_core::{AccessMode, ContentType, DriverKind, S3FilenameMode, WorkerRuntimeConfig};
use prism_protocol::{
    AuthResponse, BootstrapRequest, CreateLibraryRequest, CreateSourceRequest, LibraryDto,
    LibrarySourceAttachmentDto, MediaItemDetailDto, MediaItemSummaryDto, PendingObjectDto,
    ReadHomeResponse, SourceDto,
};
use prism_worker_lib::PrismWorkerHandle;

/// A one-page PDF with no Info dictionary, drawing `lines` as `(font size, text)` top to bottom.
fn write_bare_pdf(path: &Path, lines: &[(u32, &str)]) {
    let mut content = String::from("BT ");
    let mut y = 740;
    for (size, text) in lines {
        content.push_str(&format!("/F1 {size} Tf 1 0 0 1 72 {y} Tm ({text}) Tj "));
        y -= size * 2;
    }
    content.push_str("ET");
    let objs = [
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_string(),
        "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n".to_string(),
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >> endobj\n".to_string(),
        format!("4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n", content.len()),
        "5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj\n".to_string(),
    ];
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
            "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    std::fs::write(path, pdf).unwrap();
}

/// A short silent MP3 with no tags at all.
fn write_untagged_mp3(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=mono",
            "-t",
            "1",
        ])
        .args([
            "-map_metadata",
            "-1",
            "-id3v2_version",
            "0",
            "-write_xing",
            "0",
        ])
        .arg(path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
}

async fn get<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: String,
    token: &str,
) -> T {
    http.get(url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn untagged_music_and_id_named_pdfs_get_real_titles() {
    let media = tempfile::tempdir().unwrap();
    let books = media.path().join("Books");
    let singles = media.path().join("Music/Downloads Mix");
    std::fs::create_dir_all(&books).unwrap();
    std::fs::create_dir_all(&singles).unwrap();
    write_bare_pdf(
        &books.join("01M7TQ62A898AZ6JAVFW7H45AW-export.pdf"),
        &[
            (20, "Acme"),
            (8, "FIELD REPORT"),
            (20, "Garden Check-in session report"),
            (10, "Details"),
        ],
    );
    write_bare_pdf(
        &books.join("3f2504e0-4f89-11d3-9a0c-0305e82c3301.pdf"),
        &[(10, "12")],
    );
    write_untagged_mp3(&singles.join("- EDRO - Subliminal [Premiere]_1504125383286.mp3.mp3"));
    write_untagged_mp3(&singles.join("- TheFatRat - Fly Away feat. Anjulie (1)_1510094552984.mp3"));

    let data_dir = tempfile::tempdir().unwrap();
    // Providers point nowhere: this test needs no network.
    let worker = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Identification Test".into(),
            musicbrainz_api_base_url: Some("http://127.0.0.1:9".into()),
            coverart_api_base_url: Some("http://127.0.0.1:9".into()),
            openlibrary_api_base_url: Some("http://127.0.0.1:9".into()),
            audnexus_api_base_url: Some("http://127.0.0.1:9".into()),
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
    let token = admin.access_token.as_str();
    let src: SourceDto = http
        .post(format!("{base}/api/v1/admin/sources"))
        .bearer_auth(token)
        .json(&CreateSourceRequest {
            name: "Local".into(),
            driver_kind: DriverKind::LocalFs,
            storage_connection_id: None,
            encrypt_s3: Some(false),
            s3_filename_mode: Some(S3FilenameMode::Plaintext),
            root_path_or_prefix: media.path().to_string_lossy().to_string(),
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
    let lib: LibraryDto = http
        .post(format!("{base}/api/v1/admin/libraries"))
        .bearer_auth(token)
        .json(&CreateLibraryRequest {
            name: "Everything".into(),
            content_type: ContentType::Mixed,
            description: None,
            default_upload_source_id: None,
            default_upload_subpath: None,
            sources: vec![LibrarySourceAttachmentDto {
                source_id: src.id,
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
    http.post(format!("{base}/api/v1/admin/sources/{}/scan", src.id))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Wait until both books and both tracks are filed.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let (books, tracks) = loop {
        let read: ReadHomeResponse = get(&http, format!("{base}/api/v1/read/home"), token).await;
        let items: Vec<MediaItemSummaryDto> = get(
            &http,
            format!("{base}/api/v1/libraries/{}/items?kind=track", lib.id),
            token,
        )
        .await;
        if read.all_books.len() >= 2 && items.len() >= 2 {
            break (read.all_books, items);
        }
        assert!(tokio::time::Instant::now() < deadline, "ingest timed out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    // The PDF's heading beats a same-size brand mark; the export id is never a title.
    let mut titles: Vec<&str> = books.iter().map(|b| b.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["Garden Check-in session report", "Untitled PDF"]);

    // Only the book with no usable title waits in Pending, while still filed in Read.
    let pending: Vec<PendingObjectDto> = get(&http, format!("{base}/api/v1/pending"), token).await;
    let untitled = books.iter().find(|b| b.title == "Untitled PDF").unwrap();
    assert_eq!(pending.len(), 1, "pending: {pending:?}");
    assert_eq!(pending[0].item_id, Some(untitled.id));
    assert_eq!(
        pending[0].filename,
        "3f2504e0-4f89-11d3-9a0c-0305e82c3301.pdf"
    );

    // Untagged tracks: artist and clean title from the file name, one album for the folder.
    let mut found = Vec::new();
    for t in &tracks {
        let d: MediaItemDetailDto =
            get(&http, format!("{base}/api/v1/items/{}", t.id), token).await;
        found.push((
            d.summary.author_or_artist.unwrap_or_default(),
            d.summary.title,
        ));
    }
    found.sort();
    assert_eq!(
        found,
        [
            ("EDRO".to_string(), "Subliminal".to_string()),
            (
                "TheFatRat".to_string(),
                "Fly Away (feat. Anjulie)".to_string()
            ),
        ]
    );
    let parents: std::collections::HashSet<_> = tracks.iter().map(|t| t.parent_id).collect();
    assert_eq!(parents.len(), 1, "one album for a folder of singles");

    worker.shutdown().await;
}
