//! The import activity feed: what each job works on, and whether it runs, waits or is in line.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::Harness;
use prism_protocol::{ActivityDto, ActivityState, AuthResponse, ServerEvent, WaitReason};
use serde_json::json;
use uuid::Uuid;

/// A queued job the worker won't pick up (it may run an hour from now), so the test controls it.
async fn insert_job(h: &Harness, job_type: &str, payload: serde_json::Value, _extra: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO jobs (id, job_type, payload, state, run_after)
         VALUES ($1, $2, $3, 'queued', NOW() + INTERVAL '1 hour')",
    )
    .bind(id)
    .bind(job_type)
    .bind(payload)
    .execute(h.worker.state.db.pool())
    .await
    .unwrap();
    id
}

async fn set(h: &Harness, sql: &str, id: Uuid) {
    sqlx::query(sql)
        .bind(id)
        .execute(h.worker.state.db.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn the_feed_names_each_job_and_says_what_it_waits_on() {
    let media = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(media.path().join("Films")).unwrap();
    std::fs::write(
        media.path().join("Films/Night Train (1999).mkv"),
        b"not a video",
    )
    .unwrap();
    let h = Harness::start(media.path(), None).await;

    // A real scan shows up as done, named after the storage, in the library it files into.
    h.scan().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let feed = loop {
        let feed: ActivityDto = h.get("/api/v1/admin/activity").await;
        if feed
            .recent
            .iter()
            .any(|j| j.label == "Scanning" && j.state == ActivityState::Done)
        {
            break feed;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the scan never finished: {feed:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let scan = feed.recent.iter().find(|j| j.label == "Scanning").unwrap();
    let target = scan.target.as_ref().unwrap();
    assert_eq!(target.name, h.source.name);
    assert_eq!(target.library_id, Some(h.library.id));
    assert_eq!(
        target.library_name.as_deref(),
        Some(h.library.name.as_str())
    );

    // Hold the queue so seeded jobs stay where they are put.
    let state = &h.worker.state;
    state.jobs_paused.store(true, Ordering::Relaxed);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let feed: ActivityDto = h.get("/api/v1/admin/activity").await;
        if feed.summary.running == 0 {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "jobs never settled");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    sqlx::query("DELETE FROM jobs WHERE state IN ('queued', 'running')")
        .execute(state.db.pool())
        .await
        .unwrap();
    let file: Uuid = sqlx::query_scalar("SELECT id FROM source_objects LIMIT 1")
        .fetch_one(state.db.pool())
        .await
        .unwrap();

    let probe = insert_job(&h, "probe_object", json!({ "source_object_id": file }), "").await;
    let retry = insert_job(
        &h,
        "analyze_loudness",
        json!({ "source_object_id": file }),
        "",
    )
    .await;
    set(
        &h,
        "UPDATE jobs SET run_after = NOW() + INTERVAL '5 minutes', error_message = 'busy', attempts = 1 WHERE id = $1",
        retry,
    )
    .await;
    let feed: ActivityDto = h.get("/api/v1/admin/activity").await;
    let find =
        |feed: &ActivityDto, id: Uuid| feed.jobs.iter().find(|j| j.id == id).cloned().unwrap();
    let p = find(&feed, probe);
    assert_eq!(p.state, ActivityState::Waiting);
    assert_eq!(p.waiting_on, Some(WaitReason::Paused));
    assert_eq!(p.label, "Reading the file");
    let pt = p.target.unwrap();
    assert_eq!(pt.library_id, Some(h.library.id));
    assert!(
        pt.name == "Night Train (1999).mkv" || pt.name.contains("Night Train"),
        "named after the file or what it was filed as: {}",
        pt.name
    );
    let r = find(&feed, retry);
    assert_eq!(r.waiting_on, Some(WaitReason::Retry));
    assert_eq!(r.error_message.as_deref(), Some("busy"));
    assert!(feed.summary.paused);

    // Unpaused: an ordinary job is just in line; a cloud file waits while another downloads.
    state.jobs_paused.store(false, Ordering::Relaxed);
    sqlx::query("DELETE FROM jobs WHERE state IN ('queued', 'running')")
        .execute(state.db.pool())
        .await
        .unwrap();
    // Seeded as running so the worker doesn't pick them up.
    let downloading = insert_job(
        &h,
        "probe_object",
        json!({ "source_object_id": Uuid::now_v7(), "cloud_lane": true }),
        "",
    )
    .await;
    set(
        &h,
        "UPDATE jobs SET state = 'running', started_at = NOW() WHERE id = $1",
        downloading,
    )
    .await;
    let cloud_queued = insert_job(
        &h,
        "probe_object",
        json!({ "source_object_id": Uuid::now_v7(), "cloud_lane": true }),
        "",
    )
    .await;
    set(
        &h,
        "UPDATE jobs SET run_after = NOW() + INTERVAL '1 hour' WHERE id = $1",
        cloud_queued,
    )
    .await;
    let in_line = insert_job(
        &h,
        "enrich_metadata",
        json!({ "item_id": Uuid::now_v7() }),
        "",
    )
    .await;
    set(
        &h,
        "UPDATE jobs SET run_after = NOW() + INTERVAL '1 hour' WHERE id = $1",
        in_line,
    )
    .await;
    // A step and a provider wait reported from inside the running job.
    state.activity.begin(downloading);
    prism_worker_lib::activity::scope(state.activity.clone(), downloading, async {
        prism_worker_lib::activity::step(Some("Downloading from the cloud"));
    })
    .await;
    let feed: ActivityDto = h.get("/api/v1/admin/activity").await;
    let d = find(&feed, downloading);
    assert_eq!(d.state, ActivityState::Running);
    assert_eq!(d.step.as_deref(), Some("Downloading from the cloud"));
    assert_eq!(
        find(&feed, cloud_queued).waiting_on,
        Some(WaitReason::CloudDownload)
    );
    assert_eq!(find(&feed, in_line).state, ActivityState::Queued);
    assert_eq!(find(&feed, in_line).label, "Looking up details online");
    assert_eq!(feed.summary.running, 1);
    assert_eq!(feed.summary.waiting, 1);
    assert_eq!(feed.summary.queued, 1);

    prism_worker_lib::activity::scope(state.activity.clone(), downloading, async {
        prism_worker_lib::activity::waiting(WaitReason::Provider, Some("MusicBrainz"));
    })
    .await;
    let feed: ActivityDto = h.get("/api/v1/admin/activity").await;
    let d = find(&feed, downloading);
    assert_eq!(d.state, ActivityState::Waiting);
    assert_eq!(d.waiting_on, Some(WaitReason::Provider));
    assert_eq!(d.wait_detail.as_deref(), Some("MusicBrainz"));

    // Changes reach clients as a `jobs_changed` event.
    let mut events = state.events.subscribe();
    state.activity.touch();
    let got = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(routed) = events.recv().await {
                if matches!(routed.event, ServerEvent::JobsChanged) {
                    return;
                }
            }
        }
    })
    .await;
    assert!(got.is_ok(), "no jobs_changed event");
    state.activity.end(downloading);

    // A library's own view leaves out jobs for other libraries.
    let other = h
        .post(
            "/api/v1/admin/libraries",
            json!({ "name": "Other", "content_type": "mixed", "description": null,
                    "default_upload_source_id": null, "default_upload_subpath": null, "sources": [] }),
        )
        .await;
    let other_id = other["id"].as_str().unwrap();
    let reid = insert_job(
        &h,
        "reidentify_library",
        json!({ "library_id": other_id }),
        "",
    )
    .await;
    set(
        &h,
        "UPDATE jobs SET run_after = NOW() + INTERVAL '1 hour' WHERE id = $1",
        reid,
    )
    .await;
    let mine: ActivityDto = h
        .get(&format!(
            "/api/v1/admin/activity?library_id={}",
            h.library.id
        ))
        .await;
    assert!(mine.jobs.iter().all(|j| j.id != reid));
    let theirs: ActivityDto = h
        .get(&format!("/api/v1/admin/activity?library_id={other_id}"))
        .await;
    let r = theirs.jobs.iter().find(|j| j.id == reid).unwrap();
    assert_eq!(r.target.as_ref().unwrap().name, "Other");
    assert_eq!(r.label, "Rescanning library");

    // A failed job runs again on request; anything else can't be retried.
    let failed = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO jobs (id, job_type, payload, state, attempts, error_message, finished_at)
         VALUES ($1, 'analyze_loudness', $2, 'failed', 4, 'gone', NOW())",
    )
    .bind(failed)
    .bind(json!({ "source_object_id": Uuid::now_v7() }))
    .execute(state.db.pool())
    .await
    .unwrap();
    let feed: ActivityDto = h.get("/api/v1/admin/activity").await;
    let f = feed.recent.iter().find(|j| j.id == failed).unwrap();
    assert_eq!(f.state, ActivityState::Failed);
    assert_eq!(f.error_message.as_deref(), Some("gone"));
    let retry_status = |id: Uuid| {
        let h = &h;
        async move {
            h.http
                .post(format!("{}/api/v1/admin/jobs/{id}/retry", h.base))
                .bearer_auth(&h.token)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    assert_eq!(retry_status(failed).await, 204);
    assert_eq!(retry_status(failed).await, 404, "no longer failed");
    let (state_now, attempts): (String, i32) =
        sqlx::query_as("SELECT state, attempts FROM jobs WHERE id = $1")
            .bind(failed)
            .fetch_one(state.db.pool())
            .await
            .unwrap();
    assert!(state_now == "queued" || state_now == "running" || state_now == "succeeded");
    assert!(attempts <= 1);

    // Admins only.
    h.post(
        "/api/v1/admin/users",
        json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false}),
    )
    .await;
    let bob: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "dev-bob", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let status = h
        .http
        .get(format!("{}/api/v1/admin/activity", h.base))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status.as_u16(), 403);

    sqlx::query("DELETE FROM jobs WHERE state IN ('queued', 'running')")
        .execute(state.db.pool())
        .await
        .unwrap();
    h.worker.shutdown().await;
}
