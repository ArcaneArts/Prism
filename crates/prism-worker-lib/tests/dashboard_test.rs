//! Admin dashboard: bytes counted at the stream, transcode and relay paths, now playing from
//! heartbeats and live transcodes (with stop), usage and the activity feed. Admins only.

mod common;

use std::path::Path;
use std::time::Duration;

use axum::body::Body;
use common::Harness;
use prism_protocol::{
    AuthResponse, ClientCapabilitiesDto, CreatePlaybackSessionRequest, DashboardSummaryDto,
    MediaItemDetailDto, MediaItemSummaryDto, NowPlayingDto, PlaybackSessionResponse,
};
use reqwest::Method;
use serde_json::json;
use tower::ServiceExt;

fn make_video(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=10:duration=4",
        ])
        .args([
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn status(h: &Harness, token: &str, method: Method, path: &str) -> u16 {
    h.http
        .request(method, format!("{}{path}", h.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dashboard_counts_traffic_and_shows_what_is_playing() {
    let media = tempfile::tempdir().unwrap();
    make_video(&media.path().join("Movies/Echo (2010)/Echo (2010).webm"));
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    let echo = loop {
        let items: Vec<MediaItemSummaryDto> = h
            .get(&format!("/api/v1/libraries/{}/items", h.library.id))
            .await;
        if let Some(i) = items.into_iter().find(|i| i.title == "Echo") {
            break i;
        }
        assert!(tokio::time::Instant::now() < deadline, "Echo never filed");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    // Members get 403 everywhere on the dashboard.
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
    for (m, path) in [
        (Method::GET, "/api/v1/admin/dashboard"),
        (Method::GET, "/api/v1/admin/dashboard/now-playing"),
        (
            Method::POST,
            "/api/v1/admin/dashboard/streams/00000000-0000-0000-0000-000000000001/stop",
        ),
    ] {
        assert_eq!(status(&h, &bob.access_token, m, path).await, 403, "{path}");
    }

    // A ranged read (stream), a whole-file read (download), and a ranged read through the relay.
    let detail: MediaItemDetailDto = h.get(&format!("/api/v1/items/{}", echo.id)).await;
    let file = detail
        .files
        .iter()
        .find(|f| f.role == prism_core::MediaFileRole::Primary)
        .unwrap();
    let stream_url = format!("{}/api/v1/stream/{}", h.base, file.id);
    // The desktop app lets the computer sleep until someone uses the worker.
    let in_use = async || {
        prism_worker_lib::dashboard::in_use(&h.worker.state)
            .await
            .unwrap()
    };
    assert!(!in_use().await, "browsing the library counted as use");
    let ranged = h
        .http
        .get(&stream_url)
        .bearer_auth(&h.token)
        .header("Range", "bytes=0-999")
        .send()
        .await
        .unwrap();
    assert_eq!(ranged.status().as_u16(), 206);
    assert_eq!(ranged.bytes().await.unwrap().len(), 1000);
    for _ in 0..50 {
        if in_use().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(in_use().await, "streaming did not count as use");
    let whole = h
        .http
        .get(&stream_url)
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(whole.len() as i64, file.size_bytes);
    let relayed = prism_worker_lib::build_router(h.worker.state.clone())
        .oneshot({
            let mut req = axum::http::Request::get(format!("/api/v1/stream/{}", file.id))
                .header("Authorization", format!("Bearer {}", h.token))
                .header("Range", "bytes=0-499")
                .body(Body::empty())
                .unwrap();
            req.extensions_mut()
                .insert(prism_worker_lib::dashboard::ViaRelay);
            req
        })
        .await
        .unwrap();
    assert_eq!(
        axum::body::to_bytes(relayed.into_body(), usize::MAX)
            .await
            .unwrap()
            .len(),
        500
    );

    // A transcode (the web client can't play VP9 here), its playlist fetched.
    let play: PlaybackSessionResponse = h
        .http
        .post(format!("{}/api/v1/playback/session", h.base))
        .bearer_auth(&h.token)
        .json(&CreatePlaybackSessionRequest {
            item_id: echo.id,
            media_file_id: None,
            start_position_ms: None,
            audio_stream_index: None,
            subtitle_stream_index: None,
            retry_capped_video: false,
            retry_video_decode: false,
            capabilities: ClientCapabilitiesDto {
                requires_sdr: false,
                supports_audio_track_selection: false,
                video_codecs: vec!["h264".into()],
                audio_codecs: vec!["aac".into()],
                containers: vec!["mp4".into()],
                supports_s3_direct_decrypt: true,
                max_audio_channels: None,
                max_bitrate_bps: None,
            },
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let playlist = h
        .http
        .get(format!("{}{}", h.base, play.stream_url))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(!playlist.is_empty());

    // Two heartbeats 5 s of media apart.
    for pos in [0, 5_000] {
        h.http
            .put(format!("{}/api/v1/progress/{}", h.base, echo.id))
            .bearer_auth(&h.token)
            .json(&json!({"position_ms": pos, "percent_complete": 0.4, "playback_rate": 1.0, "completed": false,
                          "selected_audio_stream": null, "selected_subtitle_stream": null}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    let now: Vec<NowPlayingDto> = h.get("/api/v1/admin/dashboard/now-playing").await;
    assert_eq!(now.len(), 1, "{now:?}");
    let p = &now[0];
    assert_eq!(
        (p.item.id, p.user.username.as_str(), p.state.as_str()),
        (echo.id, "admin", "playing")
    );
    assert_eq!(
        (p.delivery.as_str(), p.transcode_mode.as_deref()),
        ("transcode", Some("video"))
    );
    assert_eq!(
        p.bitrate_bps,
        Some(4_160_000),
        "4 Mbps video + 160 kbps audio"
    );
    assert_eq!(p.transcode_session_id, Some(play.session_id));
    assert_eq!(
        p.decision_reason.as_deref(),
        Some(play.decision_reason.as_str())
    );
    assert!(
        play.decision_reason.contains("libx264")
            || play.decision_reason.contains("h264_videotoolbox")
    );
    assert_eq!(p.position_ms, 5_000);
    assert!(!p.via_relay && p.device_name.is_some());

    // Traffic: every byte above, the relay's apart; plays and the feed from the heartbeats.
    let expected = 1000 + file.size_bytes + 500 + playlist.len() as i64;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let s = loop {
        let s: DashboardSummaryDto = h.get("/api/v1/admin/dashboard?range=24h").await;
        if s.traffic_bytes >= expected || tokio::time::Instant::now() > deadline {
            break s;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!((s.traffic_bytes, s.relay_bytes), (expected, 500));
    assert_eq!(s.granularity, "hour");
    assert_eq!(
        s.traffic.len(),
        25,
        "every hour of the day, empty ones included"
    );
    assert_eq!(s.traffic_by_user[0].label, "Admin");
    assert_eq!(s.traffic_by_user[0].bytes, expected);
    assert_eq!(s.traffic_by_library[0].id, Some(h.library.id));
    assert_eq!((s.total_plays, s.total_played_ms), (1, 5_000));
    assert_eq!(s.usage_by_library[0].played_ms, 5_000);
    assert_eq!(s.usage_by_user[0].label, "Admin");
    assert_eq!(s.top_movies[0].item.title, "Echo");
    assert!(s.top_shows.is_empty() && s.top_albums.is_empty());
    assert_eq!(s.recent[0].user.username, "admin");
    assert_eq!(s.recent[0].item.id, echo.id);
    let week: DashboardSummaryDto = h.get("/api/v1/admin/dashboard").await;
    assert_eq!(
        (week.range.as_str(), week.traffic.len(), week.traffic_bytes),
        ("7d", 8, expected)
    );
    assert_eq!(
        status(
            &h,
            &h.token,
            Method::GET,
            "/api/v1/admin/dashboard?range=1y"
        )
        .await,
        400
    );

    // Stopping the transcode ends it; the heartbeat keeps the row, without a stop button.
    let stop = format!("/api/v1/admin/dashboard/streams/{}/stop", play.session_id);
    assert_eq!(status(&h, &h.token, Method::POST, &stop).await, 204);
    assert_eq!(status(&h, &h.token, Method::POST, &stop).await, 404);
    let now: Vec<NowPlayingDto> = h.get("/api/v1/admin/dashboard/now-playing").await;
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].transcode_session_id, None);
    h.worker.shutdown().await;
}
