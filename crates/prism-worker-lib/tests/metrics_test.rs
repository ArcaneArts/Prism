//! Prometheus `/metrics`: off by default (404), a scrape token from Settings (401 without it),
//! counters by route template, bytes served, finished jobs and scrape-time gauges. Admins only.

mod common;

use std::time::Duration;

use common::Harness;
use prism_protocol::{
    AuthResponse, MediaItemDetailDto, MediaItemSummaryDto, MetricsSettingsDto, MetricsTokenResponse,
};
use serde_json::json;

async fn scrape(h: &Harness, token: Option<&str>) -> (u16, String, String) {
    let mut req = h.http.get(format!("{}/metrics", h.base));
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    (status, ctype, resp.text().await.unwrap())
}

async fn put_settings(h: &Harness, token: &str, enabled: bool) -> reqwest::Response {
    h.http
        .put(format!("{}/api/v1/admin/settings/metrics", h.base))
        .bearer_auth(token)
        .json(&json!({ "enabled": enabled }))
        .send()
        .await
        .unwrap()
}

/// Parses the scrape with a Prometheus text parser and sums the samples of `name` whose labels
/// include every `(key, value)` pair.
fn parsed(body: &str, name: &str, labels: &[(&str, &str)]) -> f64 {
    let scrape = prometheus_parse::Scrape::parse(body.lines().map(|l| Ok(l.to_string())))
        .expect("valid Prometheus text");
    scrape
        .samples
        .iter()
        .filter(|s| s.metric == name && labels.iter().all(|(k, v)| s.labels.get(k) == Some(*v)))
        .map(|s| match s.value {
            prometheus_parse::Value::Counter(v)
            | prometheus_parse::Value::Gauge(v)
            | prometheus_parse::Value::Untyped(v) => v,
            _ => 0.0,
        })
        .sum()
}

/// The value of the first sample line starting with `prefix` (labels included).
fn sample(body: &str, prefix: &str) -> Option<f64> {
    body.lines()
        .find(|l| l.starts_with(prefix))
        .and_then(|l| l.rsplit(' ').next())
        .and_then(|v| v.parse().ok())
}

fn make_movie(path: &std::path::Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=10:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(path)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg failed");
}

async fn wait_for_probed_movie(harness: &Harness, title: &str) -> MediaItemDetailDto {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let items: Vec<MediaItemSummaryDto> = harness
            .get(&format!("/api/v1/libraries/{}/items", harness.library.id))
            .await;
        if let Some(movie) = items.into_iter().find(|item| item.title == title) {
            let detail: MediaItemDetailDto =
                harness.get(&format!("/api/v1/items/{}", movie.id)).await;
            let file = &detail.files[0];
            let probed: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM jobs WHERE job_type = 'probe_object'
                 AND payload->>'source_object_id' = $1 AND state = 'succeeded')",
            )
            .bind(file.source_object_id.to_string())
            .fetch_one(harness.worker.state.db.pool())
            .await
            .unwrap();
            if probed && file.video_codec.as_deref() == Some("h264") {
                return detail;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{title} never finished probing as H.264"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn metrics_are_off_until_an_admin_turns_them_on() {
    let media = tempfile::tempdir().unwrap();
    make_movie(&media.path().join("Movies/Sine (2002)/Sine (2002).mp4"));
    let h = Harness::start(media.path(), None).await;

    // Off by default.
    let (status, _, body) = scrape(&h, None).await;
    assert_eq!(status, 404, "{body}");
    let settings: MetricsSettingsDto = h.get("/api/v1/admin/settings/metrics").await;
    assert!(!settings.enabled);
    assert_eq!(settings.path, "/metrics");

    // Members can't see or change the setting.
    h.post(
        "/api/v1/admin/users",
        json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false}),
    )
    .await;
    let bob: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "b", "device_name": "b", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        put_settings(&h, &bob.access_token, true)
            .await
            .status()
            .as_u16(),
        403
    );
    let bob_get = h
        .http
        .get(format!("{}/api/v1/admin/settings/metrics", h.base))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(bob_get.status().as_u16(), 403);

    // Turning on mints a token, shown once.
    let on: MetricsTokenResponse = put_settings(&h, &h.token, true).await.json().await.unwrap();
    assert!(on.enabled);
    let token = on.token.expect("a token when metrics are turned on");
    let again: MetricsTokenResponse = put_settings(&h, &h.token, true).await.json().await.unwrap();
    assert!(
        again.enabled && again.token.is_none(),
        "turning on twice keeps the token"
    );

    // 401 without the token, with a wrong one, or with a user's access token.
    for bad in [None, Some("not-the-token"), Some(h.token.as_str())] {
        let (status, _, _) = scrape(&h, bad).await;
        assert_eq!(status, 401, "{bad:?}");
    }

    let sine = wait_for_probed_movie(&h, "Sine").await;

    // Counters before the traffic below, read through a real parser.
    let (_, _, before) = scrape(&h, Some(&token)).await;
    let stream_before = parsed(&before, "prism_bytes_served_total", &[("kind", "stream")]);
    let probes_before = parsed(
        &before,
        "prism_jobs_finished_total",
        &[("job_type", "probe_object"), ("result", "succeeded")],
    );
    assert_eq!(stream_before, 0.0, "{before}");
    assert!(probes_before >= 1.0, "{before}");

    // Some traffic: a second movie (scan jobs), a stream read by id, an API call.
    make_movie(&media.path().join("Movies/Cosine (2003)/Cosine (2003).mp4"));
    h.scan().await;
    wait_for_probed_movie(&h, "Cosine").await;
    let file = &sine.files[0];
    let read = h
        .http
        .get(format!("{}/api/v1/stream/{}", h.base, file.id))
        .bearer_auth(&h.token)
        .header("Range", "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(read.status().as_u16(), 206);
    assert_eq!(read.bytes().await.unwrap().len(), 1024);
    let _: serde_json::Value = h.get("/api/v1/info").await;

    let (status, ctype, body) = scrape(&h, Some(&token)).await;
    assert_eq!(status, 200, "{body}");
    assert!(ctype.starts_with("application/openmetrics-text"), "{ctype}");
    assert!(
        body.trim_end().ends_with("# EOF"),
        "OpenMetrics ends with # EOF"
    );
    assert!(
        body.contains(&format!(
            "prism_build_info{{version=\"{}\"}} 1",
            env!("CARGO_PKG_VERSION")
        )),
        "{body}"
    );

    // The parser accepts the whole scrape, and the counters moved.
    assert!(
        parsed(&body, "prism_bytes_served_total", &[("kind", "stream")]) >= stream_before + 1024.0,
        "{body}"
    );
    assert!(
        parsed(
            &body,
            "prism_jobs_finished_total",
            &[("job_type", "probe_object"), ("result", "succeeded")]
        ) > probes_before,
        "{body}"
    );
    assert!(
        parsed(
            &body,
            "prism_http_requests_total",
            &[("route", "/api/v1/info"), ("status", "200")]
        ) >= 1.0
    );

    // Requests by route template, never the raw id.
    let info = sample(
        &body,
        "prism_http_requests_total{method=\"GET\",route=\"/api/v1/info\",status=\"200\"}",
    );
    assert!(info.unwrap_or(0.0) >= 1.0, "{body}");
    assert!(
        body.contains("route=\"/api/v1/stream/{file_id}\""),
        "stream counted by its template: {body}"
    );
    assert!(
        !body.contains(&file.id.to_string()),
        "an id leaked into a label"
    );
    assert!(
        body.contains("prism_http_request_duration_seconds_bucket{le=\"0.005\",method=\"GET\",route=\"/api/v1/info\"}")
            || body.contains("prism_http_request_duration_seconds_bucket{method=\"GET\",route=\"/api/v1/info\",le=\"0.005\"}"),
        "latency histogram per route: {body}"
    );

    // Bytes served, by kind and relay.
    let streamed = sample(
        &body,
        "prism_bytes_served_total{kind=\"stream\",via_relay=\"false\"}",
    );
    assert!(streamed.unwrap_or(0.0) >= 1024.0, "{body}");

    // Jobs finished during the scan, and the scrape-time gauges.
    assert!(
        body.contains("prism_jobs_finished_total{job_type=\"probe_object\",result=\"succeeded\"}"),
        "{body}"
    );
    for gauge in [
        "prism_job_queue_depth ",
        "prism_transcodes_active 0",
        "prism_watch_party_rooms 0",
        "prism_db_pool_connections ",
        "prism_db_pool_idle_connections ",
    ] {
        assert!(body.contains(gauge), "missing {gauge}: {body}");
    }
    let lib_bytes = sample(
        &body,
        &format!(
            "prism_library_bytes{{library=\"{}\",library_id=\"{}\"}}",
            h.library.name, h.library.id
        ),
    );
    assert!(lib_bytes.unwrap_or(0.0) > 1000.0, "{body}");

    // Rotating the token retires the old one.
    let rotated: MetricsTokenResponse = h
        .http
        .post(format!("{}/api/v1/admin/settings/metrics/token", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let new_token = rotated.token.unwrap();
    assert_ne!(new_token, token);
    assert_eq!(scrape(&h, Some(&token)).await.0, 401);
    assert_eq!(scrape(&h, Some(&new_token)).await.0, 200);

    // Off again: 404, and the token is forgotten.
    let off: MetricsTokenResponse = put_settings(&h, &h.token, false)
        .await
        .json()
        .await
        .unwrap();
    assert!(!off.enabled && off.token.is_none());
    assert_eq!(scrape(&h, Some(&new_token)).await.0, 404);

    h.worker.shutdown().await;
}
