use super::*;

async fn wait_for_enrichment(worker: &Harness, count: usize) {
    wait_until("book enrichment", || async {
        let jobs: Vec<Value> = worker.get("/api/v1/admin/jobs").await;
        let lookups: Vec<_> = jobs
            .iter()
            .filter(|job| job["job_type"] == "enrich_metadata")
            .collect();
        assert!(
            !lookups.iter().any(|job| job["state"] == "failed"),
            "{lookups:?}"
        );
        (lookups.len() >= count && lookups.iter().all(|job| job["state"] == "succeeded"))
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn manual_identification_wins_during_isbn_search_and_cover_download() {
    for path in ["/search.json", "/b/id/"] {
        let media = tempfile::tempdir().unwrap();
        write_pdf(&media.path().join("9780306406157.pdf"), &[(10, "42")], &[]);
        let pause = Arc::new(Pause {
            path,
            started: Notify::new(),
            resume: Notify::new(),
        });
        let (mock, _) = serve_mock(Some(pause.clone())).await;
        let worker = Harness::start(media.path(), Some(&mock)).await;
        worker.scan().await;
        tokio::time::timeout(Duration::from_secs(30), pause.started.notified())
            .await
            .expect("provider reached");
        let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
        let item = format!("/api/v1/items/{}", read.all_books[0].id);
        let person = (path == "/b/id/").then_some("Chosen Author");
        worker
            .post(
                &format!("{item}/identify"),
                json!({
                    "provider":"openlibrary", "external_id":"OL55W", "item_kind":"ebook",
                    "title":"Personal Notes", "person":person
                }),
            )
            .await;
        pause.resume.notify_one();
        wait_for_enrichment(&worker, 1).await;
        let detail: MediaItemDetailDto = worker.get(&item).await;
        assert_eq!(
            detail.summary.identification_state,
            prism_core::IdentificationState::Manual
        );
        assert_eq!(detail.summary.title, "Personal Notes");
        assert_eq!(detail.summary.author_or_artist.as_deref(), person);
        assert_eq!(detail.summary.poster_artifact_id, None);
        worker.worker.shutdown().await;
    }
}

#[tokio::test]
async fn isbn_search_must_confirm_the_requested_edition() {
    let media = tempfile::tempdir().unwrap();
    for (title, isbn) in [("My Notes", "0-8044-2957-X"), ("My Log", "9780441569595")] {
        let folder = media.path().join(title);
        std::fs::create_dir(&folder).unwrap();
        write_pdf(&folder.join("book.pdf"), &[], &[("Title", title)]);
        std::fs::write(
            folder.join("metadata.opf"),
            format!("<metadata><dc:identifier>urn:isbn:{isbn}</dc:identifier></metadata>"),
        )
        .unwrap();
    }
    let (mock, seen) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    worker.scan().await;
    wait_for_enrichment(&worker, 2).await;
    let queries = seen.lock().unwrap().clone();
    for isbn in ["080442957X", "9780441569595"] {
        assert!(
            queries
                .iter()
                .any(|(_, query, _)| query.contains(&format!("q=isbn:{isbn}"))),
            "{queries:?}"
        );
    }
    let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
    assert_eq!(read.all_books.len(), 2);
    for book in read.all_books {
        let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{}", book.id)).await;
        assert!(
            detail.external_ids.get("openlibrary").is_none(),
            "{}: {}",
            book.title,
            detail.external_ids
        );
        assert_eq!(detail.summary.author_or_artist, None);
        assert_eq!(detail.summary.poster_artifact_id, None);
        assert_eq!(detail.summary.year, None);
    }
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn only_verified_isbn_names_leave_pending_after_online_matching_is_enabled() {
    let media = tempfile::tempdir().unwrap();
    let filenames = [
        "ISBN-13 978-0-306-40615-7.pdf",
        "9780140328721.pdf",
        "978-0-306-40615-8.pdf",
    ];
    for filename in filenames {
        write_pdf(&media.path().join(filename), &[(10, "42")], &[]);
    }
    let (mock, seen) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    worker
        .put(
            "/api/v1/admin/settings/features",
            json!({"online_metadata_enabled": false}),
        )
        .await;
    worker.scan().await;
    let books = wait_until("untitled books in Read", || async {
        let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
        (read.all_books.len() == 3).then_some(read.all_books)
    })
    .await;
    for book in books {
        assert_eq!(book.title, "Untitled PDF");
    }
    for filename in filenames {
        let probe = worker
            .post("/api/v1/identify/probe", json!({"filename": filename}))
            .await;
        assert!(probe["confident_match"].is_null(), "{probe}");
    }
    assert!(seen.lock().unwrap().is_empty());
    worker
        .put(
            "/api/v1/admin/settings/features",
            json!({"online_metadata_enabled": true}),
        )
        .await;
    worker
        .post(
            &format!("/api/v1/admin/libraries/{}/reidentify", worker.library.id),
            json!({}),
        )
        .await;
    wait_for_enrichment(&worker, 2).await;
    let searches = seen.lock().unwrap().clone();
    let queries: Vec<_> = searches
        .iter()
        .filter(|(path, _, _)| path == "/search.json")
        .collect();
    assert_eq!(queries.len(), 2, "{queries:?}");
    for (_, query, _) in queries {
        assert!(
            query.contains("q=isbn:") && query.contains("fields=") && query.contains(",isbn"),
            "{query}"
        );
        assert!(!query.contains("Untitled") && !query.contains(".pdf"));
    }
    let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
    let matched = read
        .all_books
        .iter()
        .find(|book| book.title == "Field Notes")
        .unwrap();
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{}", matched.id)).await;
    assert_eq!(detail.external_ids["openlibrary"], "OL55W");
    assert_eq!(
        detail.summary.author_or_artist.as_deref(),
        Some("Robin Lake")
    );
    assert_eq!(detail.summary.year, Some(1998));
    assert!(detail.summary.poster_artifact_id.is_some());
    assert_eq!(
        detail.ebook_meta.unwrap().isbn.as_deref(),
        Some("9780306406157")
    );
    let pending: Vec<PendingObjectDto> = worker.get("/api/v1/pending").await;
    assert_eq!(pending.len(), 2);
    assert!(pending
        .iter()
        .all(|entry| filenames[1..].contains(&entry.filename.as_str())));
    worker.worker.shutdown().await;
}
