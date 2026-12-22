use super::*;

pub(super) fn catalog(search: &str) -> Option<Value> {
    let (key, author) = match search {
        "Winter Garden" => ("OL11W", "Alice Brown"),
        "Silver Bay" => ("OL12W", "Rose Hill"),
        "Rose Hill" => ("OL13W", "Silver Bay"),
        "Summer Night" => ("OL14W", "Seven Days"),
        "Night Sky" => ("OL15W", "Robin Dale"),
        "Robin Dale" => return Some(json!({"error":"no search results available"})),
        "Alice Brown" => return Some(json!({"numFound":0, "num_found":0, "docs":[]})),
        _ => return None,
    };
    Some(json!({"numFound":1, "docs":[{
        "key":format!("/works/{key}"), "title":search, "author_name":[author],
        "first_publish_year":1994, "cover_i":11
    }]}))
}

#[tokio::test]
async fn import_checks_both_credit_orders_for_one_exact_work() {
    let media = tempfile::tempdir().unwrap();
    let (mock, seen) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    for filename in [
        "Alice Brown - Winter Garden.pdf",
        "Winter_Garden_-_Alice_Brown_[Retail].epub",
    ] {
        let result = worker
            .post("/api/v1/identify/probe", json!({"filename":filename}))
            .await;
        assert_eq!(
            result["confident_match"]["external_id"], "OL11W",
            "{result}"
        );
        assert_eq!(result["confident_match"]["person"], "Alice Brown");
    }
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 4, "{requests:?}");
    for (title, author) in [
        ("Winter Garden", "Alice Brown"),
        ("Alice Brown", "Winter Garden"),
    ] {
        assert!(requests.iter().any(|(_, query, _)| {
            query.contains(&format!("q={title}")) && query.contains(&format!("author={author}"))
        }));
    }
    for filename in [
        "Silver Bay - Rose Hill.epub",
        "Summer Night - Seven Days.pdf",
        "Winter Garden - Dana Brown.pdf",
        "Night Sky - Robin Dale.epub",
    ] {
        let result = worker
            .post("/api/v1/identify/probe", json!({"filename":filename}))
            .await;
        assert!(result["confident_match"].is_null(), "{result}");
    }
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn scans_only_replace_ambiguous_filename_titles_with_corroborated_credits() {
    let media = tempfile::tempdir().unwrap();
    let embedded = "Winter Garden - Alice Brown";
    write_pdf(
        &media.path().join(format!("{embedded}.pdf")),
        &[],
        &[("Title", embedded)],
    );
    for filename in [
        "Alice Brown - Winter Garden.pdf",
        "Silver Bay - Rose Hill.pdf",
    ] {
        write_pdf(&media.path().join(filename), &[(10, "42")], &[]);
    }
    let (mock, _) = start_mock().await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    worker.scan().await;
    wait_for_enrichment(&worker, 3).await;
    let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
    let mut titles: Vec<_> = read
        .all_books
        .iter()
        .map(|book| book.title.as_str())
        .collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        ["Silver Bay - Rose Hill", "Winter Garden", embedded]
    );
    for book in read.all_books {
        let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{}", book.id)).await;
        if book.title == "Winter Garden" {
            assert_eq!(
                detail.summary.author_or_artist.as_deref(),
                Some("Alice Brown")
            );
            assert_eq!(detail.external_ids["openlibrary"], "OL11W");
            assert_eq!(detail.summary.year, Some(1994));
            assert!(detail.summary.poster_artifact_id.is_some());
        } else {
            assert!(detail.external_ids.get("openlibrary").is_none());
            assert_eq!(detail.summary.author_or_artist, None);
            assert_eq!(detail.summary.poster_artifact_id, None);
        }
    }
    let pending: Vec<PendingObjectDto> = worker.get("/api/v1/pending").await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].filename, "Silver Bay - Rose Hill.pdf");
    let choices: IdentifySuggestionsResponse = worker
        .get(&format!(
            "/api/v1/pending/{}/suggestions",
            pending[0].source_object_id
        ))
        .await;
    assert_eq!(choices.suggestions.len(), 2);
    let choice = choices
        .suggestions
        .iter()
        .find(|choice| choice.external_id == "OL12W")
        .unwrap();
    worker
        .post(
            &format!(
                "/api/v1/pending/{}/suggestions/{}/apply",
                pending[0].source_object_id, choice.id
            ),
            json!({}),
        )
        .await;
    worker
        .put(
            "/api/v1/admin/settings/features",
            json!({"online_metadata_enabled":false}),
        )
        .await;
    let queued = worker
        .post(
            &format!("/api/v1/admin/libraries/{}/reidentify", worker.library.id),
            json!({}),
        )
        .await;
    wait_until("offline re-identification", || async {
        let jobs: Vec<Value> = worker.get("/api/v1/admin/jobs").await;
        jobs.into_iter()
            .find(|job| job["id"] == queued["job_id"] && job["state"] == "succeeded")
    })
    .await;
    let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
    for (title, author) in [
        ("Winter Garden", "Alice Brown"),
        ("Silver Bay", "Rose Hill"),
    ] {
        assert!(
            read.all_books
                .iter()
                .any(|book| book.title == title && book.author_or_artist.as_deref() == Some(author)),
            "lost {title} by {author} on rescan: {read:?}"
        );
    }
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn manual_choice_during_the_second_search_wins() {
    let media = tempfile::tempdir().unwrap();
    write_pdf(
        &media.path().join("Winter Garden - Alice Brown.pdf"),
        &[(10, "42")],
        &[],
    );
    let pause = Arc::new(Pause {
        path: "/search.json",
        started: Notify::new(),
        resume: Notify::new(),
    });
    let (mock, _) = serve_mock(Some(pause.clone())).await;
    let worker = Harness::start(media.path(), Some(&mock)).await;
    worker.scan().await;
    let search = || tokio::time::timeout(Duration::from_secs(30), pause.started.notified());
    search().await.expect("first order");
    pause.resume.notify_one();
    search().await.expect("reverse order");
    let read: ReadHomeResponse = worker.get("/api/v1/read/home").await;
    let item = format!("/api/v1/items/{}", read.all_books[0].id);
    worker
        .post(
            &format!("{item}/identify"),
            json!({
                "provider":"openlibrary", "external_id":"OL42W", "item_kind":"ebook",
                "title":"Private Journal", "person":"Sam Green"
            }),
        )
        .await;
    pause.resume.notify_one();
    wait_for_enrichment(&worker, 1).await;
    let detail: MediaItemDetailDto = worker.get(&item).await;
    assert_eq!(detail.summary.title, "Private Journal");
    assert_eq!(
        detail.summary.author_or_artist.as_deref(),
        Some("Sam Green")
    );
    assert_eq!(detail.external_ids["openlibrary"], "OL42W");
    assert_eq!(detail.summary.poster_artifact_id, None);
    assert_eq!(detail.summary.year, None);
    worker.worker.shutdown().await;
}
