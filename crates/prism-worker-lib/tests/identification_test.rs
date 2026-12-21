//! End-to-end identification of owned files whose metadata is missing or useless: untagged music
//! named `Artist - Title`, and PDFs named by an export id.

mod common;

use std::time::Duration;

use common::{write_mp3, write_pdf, Harness};
use prism_protocol::{MediaItemDetailDto, MediaItemSummaryDto, PendingObjectDto, ReadHomeResponse};
use serde_json::{json, Value};

#[test]
fn pdf_credits_fill_only_consistent_gaps_after_headings_and_sidecars() {
    let media = tempfile::tempdir().unwrap();
    let path = media.path().join("An Island by Robin Lake.pdf");
    let info = [
        ("Title", "Microsoft Word - RPT_final.docx"),
        ("Author", "Unknown Author"),
    ];
    let scan = || prism_media::ebook::scan_ebook_file(&path).unwrap();
    write_pdf(&path, &[], &info);
    let book = scan();
    assert_eq!(book.title.as_deref(), Some("An Island"));
    assert_eq!(book.author.as_deref(), Some("Robin Lake"));
    write_pdf(&path, &[(24, "Another Story")], &info);
    let book = scan();
    assert_eq!(book.title.as_deref(), Some("Another Story"));
    assert_eq!(book.author, None);
    std::fs::write(
        media.path().join("metadata.opf"),
        "<metadata><dc:title>Local Notes</dc:title><dc:creator>Grace Hopper</dc:creator></metadata>",
    ).unwrap();
    write_pdf(&path, &[], &[("Title", "Unknown"), ("Author", "Unknown")]);
    let book = scan();
    assert_eq!(book.title.as_deref(), Some("Local Notes"));
    assert_eq!(book.author.as_deref(), Some("Grace Hopper"));
    write_pdf(
        &path,
        &[],
        &[("Title", "Ship Log"), ("Author", "Ada Lovelace")],
    );
    let book = scan();
    assert_eq!(book.title.as_deref(), Some("Ship Log"));
    assert_eq!(book.author.as_deref(), Some("Ada Lovelace"));
}

#[tokio::test]
async fn generic_document_stays_readable_until_a_manual_match_survives_rescan() {
    let media = tempfile::tempdir().unwrap();
    let filename = "Scan 2025-02-18 13.15.09.pdf";
    let path = media.path().join(filename);
    write_pdf(&path, &[(10, "42")], &[]);
    write_pdf(
        &media.path().join("Scan 2025-02-18 13.16.10.pdf"),
        &[(22, "Annual Audit Report"), (10, "47")],
        &[],
    );
    write_pdf(
        &media.path().join("book (5).pdf"),
        &[],
        &[("Title", "Book"), ("Author", "Robin Lake")],
    );
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    let books = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
            if read.all_books.len() == 3 {
                break read.all_books;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("all three documents in Read");
    let mut titles: Vec<_> = books.iter().map(|book| book.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["Annual Audit Report", "Book", "Untitled PDF"]);
    let untitled = books
        .iter()
        .find(|book| book.title == "Untitled PDF")
        .unwrap();
    let pending: Vec<PendingObjectDto> = worker.get("/api/v1/pending").await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].filename, filename);
    assert_eq!(pending[0].item_id, Some(untitled.id));
    let item_path = format!("/api/v1/items/{}", untitled.id);
    let detail: MediaItemDetailDto = worker.get(&item_path).await;
    let file_id = detail.files[0].id;
    let bytes = worker
        .http
        .get(format!("{}/api/v1/stream/{file_id}", worker.base))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), std::fs::read(&path).unwrap());
    worker
        .post(
            &format!("{item_path}/identify"),
            json!({
                "provider": "openlibrary", "external_id": "OL123W", "item_kind": "ebook",
                "title": "Field Notes", "person": "Taylor Reed"
            }),
        )
        .await;
    let job = worker
        .post(
            &format!("/api/v1/admin/libraries/{}/reidentify", worker.library.id),
            json!({}),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let jobs: Vec<Value> = worker.get("/api/v1/admin/jobs").await;
            if jobs
                .iter()
                .any(|entry| entry["id"] == job["job_id"] && entry["state"] == "succeeded")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("Rescan all finished");
    let updated: MediaItemDetailDto = worker.get(&item_path).await;
    assert_eq!(updated.files[0].id, file_id);
    assert_eq!(updated.summary.title, "Field Notes");
    assert_eq!(
        updated.ebook_meta.unwrap().author.as_deref(),
        Some("Taylor Reed")
    );
    assert_eq!(updated.external_ids["openlibrary"], "OL123W");
    assert!(worker
        .get::<Vec<PendingObjectDto>>("/api/v1/pending")
        .await
        .is_empty());
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn untagged_music_and_id_named_pdfs_get_real_titles() {
    let media = tempfile::tempdir().unwrap();
    let books = media.path().join("Books");
    let singles = media.path().join("Music/Downloads Mix");
    std::fs::create_dir_all(&books).unwrap();
    std::fs::create_dir_all(&singles).unwrap();
    write_pdf(
        &books.join("01M7TQ62A898AZ6JAVFW7H45AW-export.pdf"),
        &[
            (20, "Acme"),
            (8, "FIELD REPORT"),
            (20, "Garden Check-in session report"),
            (10, "Details"),
        ],
        &[],
    );
    write_pdf(
        &books.join("3f2504e0-4f89-11d3-9a0c-0305e82c3301.pdf"),
        &[(10, "12")],
        &[],
    );
    write_mp3(
        &singles.join("- EDRO - Subliminal [Premiere]_1504125383286.mp3.mp3"),
        &[],
    );
    write_mp3(
        &singles.join("- TheFatRat - Fly Away feat. Anjulie (1)_1510094552984.mp3"),
        &[],
    );

    // Providers point nowhere: this test needs no network.
    let h = Harness::start(media.path(), None).await;
    h.scan().await;

    // Wait until both books and both tracks are filed.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let (books, tracks) = loop {
        let read: ReadHomeResponse = h.get("/api/v1/read/home").await;
        let items: Vec<MediaItemSummaryDto> = h
            .get(&format!(
                "/api/v1/libraries/{}/items?kind=track",
                h.library.id
            ))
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
    let pending: Vec<PendingObjectDto> = h.get("/api/v1/pending").await;
    let untitled = books.iter().find(|b| b.title == "Untitled PDF").unwrap();
    assert_eq!(pending.len(), 1, "pending: {pending:?}");
    assert_eq!(pending[0].item_id, Some(untitled.id));
    assert_eq!(
        pending[0].filename,
        "3f2504e0-4f89-11d3-9a0c-0305e82c3301.pdf"
    );

    // Untagged tracks: artist and clean title from the file name.
    let mut found = Vec::new();
    for t in &tracks {
        let d: MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", t.id)).await;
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
    // A download folder of songs by different artists is not an album: each track is its own
    // single by its artist, the way streaming services show singles.
    let parents: std::collections::HashSet<_> = tracks.iter().map(|t| t.parent_id).collect();
    assert_eq!(parents.len(), 2, "each loose download is its own single");
    let albums: Vec<MediaItemSummaryDto> = h
        .get(&format!(
            "/api/v1/libraries/{}/items?kind=album",
            h.library.id
        ))
        .await;
    let mut singles: Vec<(String, String)> = Vec::new();
    for a in &albums {
        let d: MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", a.id)).await;
        singles.push((
            d.summary.author_or_artist.unwrap_or_default(),
            d.summary.title,
        ));
    }
    singles.sort();
    assert_eq!(
        singles,
        [
            ("EDRO".to_string(), "Subliminal".to_string()),
            (
                "TheFatRat".to_string(),
                "Fly Away (feat. Anjulie)".to_string()
            ),
        ]
    );

    h.worker.shutdown().await;
}
