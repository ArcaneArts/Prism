//! Captions stored inside a video file are listed next to sidecars, read out of the file as WebVTT
//! once for everyone who asks, and guarded like sidecars. The S3 cases are in
//! `remote_transcode_test`.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use common::Harness;
use prism_worker_lib::{build_router, dashboard::ViaRelay};
use serde_json::{json, Value};
use tower::ServiceExt;

/// Media tools that note every caption extraction, and hold those of a "Held" film while the
/// `hold` file exists.
static TOOLS: LazyLock<PathBuf> = LazyLock::new(|| {
    // Test runners may give every test a process of its own.
    let dir = format!("embedded-subtitles-{}", std::process::id());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for tool in ["ffmpeg", "ffprobe"] {
        let found = Command::new("which").arg(tool).output().unwrap();
        let real = String::from_utf8(found.stdout).unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in *' webvtt '*)\n  echo \"$*\" >> '{dir}/extractions'\n  \
             case \"$*\" in *Held*) while [ -e '{dir}/hold' ]; do sleep 0.05; done;; esac;;\nesac\n\
             exec '{real}' \"$@\"\n",
            dir = dir.display(),
            real = real.trim(),
        );
        let path = dir.join(tool);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::env::set_var("PRISM_MEDIA_TOOLS_DIR", &dir);
    dir
});

fn extractions(film: &str) -> usize {
    std::fs::read_to_string(TOOLS.join("extractions"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(film))
        .count()
}

const ASS: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\pos(10,10)\\c&HFF0000&}Styled\\Nsign\n\
Dialogue: 1,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\pos(12,12)}Styled\\Nsign\n\
Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100 0 100{\\p0}\n";

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// An MKV with English, an English commentary, forced French, German for the hard of hearing and
/// styled Japanese captions. File streams 2 to 6.
fn make_film(path: &Path, opening: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut command = Command::new("ffmpeg");
    command.args(["-nostdin", "-v", "error", "-y"]).args([
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=160x90:rate=10:duration=12",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=12",
    ]);
    for (name, text) in [
        ("en.srt", format!("1\n00:00:01,000 --> 00:00:02,500\n{opening}\n\n2\n00:00:10,000 --> 00:00:11,000\nClosing line\n")),
        ("note.srt", "1\n00:00:01,000 --> 00:00:02,000\nWe shot this twice\n".into()),
        ("fr.srt", "1\n00:00:03,000 --> 00:00:04,000\nPanneau\n".into()),
        ("de.srt", "1\n00:00:01,000 --> 00:00:02,000\n[Donner]\n".into()),
        ("ja.ass", ASS.into()),
    ] {
        let file = scratch.path().join(name);
        std::fs::write(&file, text).unwrap();
        command.arg("-i").arg(file);
    }
    for input in 0..7 {
        command.arg("-map").arg(input.to_string());
    }
    command.args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "20"]);
    command.args(["-pix_fmt", "yuv420p", "-c:a", "aac", "-c:s", "copy"]);
    for (track, language, title, flags) in [
        (0, "eng", "", "default"),
        (1, "eng", "Commentary", "0"),
        (2, "fre", "", "forced"),
        (3, "ger", "", "hearing_impaired"),
        (4, "jpn", "Signs", "0"),
    ] {
        command
            .arg(format!("-metadata:s:s:{track}"))
            .arg(format!("language={language}"))
            .arg(format!("-metadata:s:s:{track}"))
            .arg(format!("title={title}"))
            .arg(format!("-disposition:s:{track}"))
            .arg(flags);
    }
    run(command.arg(path));
}

/// A cue's start and end in milliseconds, and its text.
type Cue = (i64, i64, String);

fn cues(vtt: &str) -> Vec<Cue> {
    let ms = |time: &str| {
        let parts = time.split([':', '.']).map(|part| part.parse::<i64>());
        match parts.collect::<Result<Vec<_>, _>>().as_deref() {
            Ok([minutes, seconds, millis]) => (minutes * 60 + seconds) * 1000 + millis,
            _ => panic!("{time}"),
        }
    };
    let mut blocks = vtt.trim_end().split("\n\n");
    assert_eq!(blocks.next(), Some("WEBVTT"), "{vtt}");
    blocks
        .map(|block| {
            let (times, text) = block.split_once('\n').unwrap();
            let (start, end) = times.split_once(" --> ").unwrap();
            (ms(start), ms(end), text.to_owned())
        })
        .collect()
}

/// The captions the film holds in one stream, on its own clock: encoders may start a film's
/// picture and captions a few milliseconds late.
fn expected(film: &Path, stream: i32, texts: &[&str]) -> Vec<Cue> {
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-of", "json", "-select_streams"])
        .arg(stream.to_string())
        .args(["-show_entries"])
        .arg("format=start_time:packet=pts_time,duration_time,size")
        .arg(film)
        .output()
        .unwrap();
    let probe: Value = serde_json::from_slice(&probe.stdout).unwrap();
    let ms = |value: &Value| (value.as_str().unwrap().parse::<f64>().unwrap() * 1000.0).round();
    let zero = ms(&probe["format"]["start_time"]);
    let packets = probe["packets"].as_array().unwrap().iter();
    // MP4 fills the time between captions with empty ones.
    packets
        .filter(|packet| packet["size"] != "2")
        .zip(texts)
        .map(|(packet, text)| {
            let start = ms(&packet["pts_time"]) - zero;
            let end = start + ms(&packet["duration_time"]);
            (start as i64, end as i64, (*text).to_owned())
        })
        .collect()
}

async fn item(h: &Harness, title: &str) -> (String, Value) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        let items: Vec<Value> = h
            .get(&format!("/api/v1/libraries/{}/items", h.library.id))
            .await;
        if let Some(found) = items.iter().find(|item| {
            item["title"]
                .as_str()
                .is_some_and(|name| name.contains(title))
        }) {
            let id = found["id"].as_str().unwrap().to_owned();
            let detail: Value = h.get(&format!("/api/v1/items/{id}")).await;
            if detail["files"][0]["audio_streams"]
                .as_array()
                .is_some_and(|streams| !streams.is_empty())
            {
                return (id, detail["files"][0].clone());
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{title} was never probed"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn session_request(item: &str, containers: &[&str]) -> Value {
    json!({
        "item_id": item, "capabilities": {"video_codecs": ["h264"], "audio_codecs": ["aac"],
            "containers": containers, "supports_s3_direct_decrypt": false}
    })
}

async fn tracks(h: &Harness, item: &str) -> Vec<Value> {
    let session = h
        .post(
            "/api/v1/playback/session",
            session_request(item, &["mkv", "mp4"]),
        )
        .await;
    assert_eq!(session["delivery"], "worker_stream");
    session["subtitles"].as_array().unwrap().clone()
}

fn labels(tracks: &[Value]) -> Vec<&str> {
    tracks
        .iter()
        .map(|track| track["label"].as_str().unwrap())
        .collect()
}

/// Asks again while the worker is still reading the film, as the web player does.
async fn captions(h: &Harness, token: &str, url: &str) -> (u16, String) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        let response = h
            .http
            .get(format!("{}{url}", h.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        if status != 202 {
            return (status, response.text().await.unwrap());
        }
        assert!(tokio::time::Instant::now() < deadline, "never extracted");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn track_url(tracks: &[Value], label: &str) -> String {
    let track = tracks.iter().find(|track| track["label"] == label);
    track.unwrap_or_else(|| panic!("no {label} in {:?}", labels(tracks)))["url"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn scratch(h: &Harness) -> Vec<String> {
    let dir = h.worker.state.config.data_dir.join("tmp/subtitles");
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn text_tracks_inside_a_film_are_listed_and_served_as_webvtt() {
    LazyLock::force(&TOOLS);
    let media = tempfile::tempdir().unwrap();
    let film = media
        .path()
        .join("Movies/Harbor Lights (2021)/Harbor Lights (2021).mkv");
    make_film(&film, "The harbor is <i>open</i>.");
    std::fs::write(
        film.with_extension("de.srt"),
        "1\n00:00:01,000 --> 00:00:02,000\nSeparate\n",
    )
    .unwrap();
    let clip = media
        .path()
        .join("Movies/Paper Boats (2022)/Paper Boats (2022).mp4");
    std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
    run(Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(&film)
        .args([
            "-map", "0:v", "-map", "0:a", "-map", "0:s:0", "-c", "copy", "-c:s", "mov_text",
        ])
        .arg(&clip));
    let h = Harness::start(media.path(), None).await;
    h.scan().await;

    let (id, file) = item(&h, "Harbor Lights").await;
    let list = tracks(&h, &id).await;
    assert_eq!(
        labels(&list),
        [
            "German",
            "English",
            "English · Commentary",
            "French (Forced)",
            "German (SDH)",
            "Japanese"
        ]
    );
    let flags: Vec<_> = list
        .iter()
        .map(|track| {
            (
                track["language"].as_str().unwrap(),
                track["is_default"].as_bool().unwrap(),
                track["is_forced"].as_bool().unwrap(),
                track["stream_index"].as_i64(),
            )
        })
        .collect();
    assert_eq!(
        flags,
        [
            ("de", false, false, None),
            ("en", true, false, Some(2)),
            ("en", false, false, Some(3)),
            ("fr", false, true, Some(4)),
            ("de", false, false, Some(5)),
            ("ja", false, false, Some(6)),
        ]
    );
    // The same track keeps its id in the next session, so a player can keep it selected.
    assert_eq!(tracks(&h, &id).await, list);

    let english = track_url(&list, "English");
    let (status, vtt) = captions(&h, &h.token, &english).await;
    assert_eq!(status, 200, "{vtt}");
    let lines = ["The harbor is <i>open</i>.", "Closing line"];
    assert_eq!(cues(&vtt), expected(&film, 2, &lines));
    assert_eq!(cues(&vtt).len(), 2);
    let (_, signs) = captions(&h, &h.token, &track_url(&list, "Japanese")).await;
    // One of the three: the second repeats it on another layer and the third is a drawing.
    assert_eq!(cues(&signs), expected(&film, 6, &["Styled\nsign"]));

    // A second viewer reuses the result. A film replaced on disk is read again.
    assert_eq!(captions(&h, &h.token, &english).await.1, vtt);
    assert_eq!(extractions("Harbor Lights"), 2);
    make_film(&film, "The harbor is closed.");
    let (_, replaced) = captions(&h, &h.token, &english).await;
    assert!(replaced.contains("The harbor is closed."), "{replaced}");
    assert_eq!(extractions("Harbor Lights"), 3);
    assert!(
        scratch(&h).iter().all(|name| name.ends_with(".vtt")),
        "{:?}",
        scratch(&h)
    );

    let (boats, _) = item(&h, "Paper Boats").await;
    let list = tracks(&h, &boats).await;
    assert_eq!(labels(&list), ["English"]);
    let (_, vtt) = captions(&h, &h.token, &track_url(&list, "English")).await;
    assert_eq!(cues(&vtt), expected(&clip, 2, &lines));

    // Cast links carry the same tracks for a receiver that has nothing but the link.
    let link = h
        .post(
            "/api/v1/cast/links",
            json!({"item_id": id, "receiver": "airplay"}),
        )
        .await;
    let cast = link["subtitles"].as_array().unwrap();
    assert_eq!(cast.len(), 6);
    let response = reqwest::get(track_url(cast, "French (Forced)"))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-type"],
        "text/vtt; charset=utf-8"
    );
    assert!(response.text().await.unwrap().contains("Panneau"));

    // Only text tracks of this file are served.
    let file = file["id"].as_str().unwrap();
    for stream in ["0", "1", "7", "-1"] {
        let url = format!("/api/v1/subtitles/{file}/{stream}");
        assert_eq!(captions(&h, &h.token, &url).await.0, 404, "stream {stream}");
    }
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_damaged_track_fails_alone_and_the_film_still_converts() {
    LazyLock::force(&TOOLS);
    let media = tempfile::tempdir().unwrap();
    let film = media
        .path()
        .join("Movies/Broken Reel (2020)/Broken Reel (2020).mkv");
    make_film(&film, "Opening line");
    let mut bytes = std::fs::read(&film).unwrap();
    for text in ["Opening line", "Closing line"] {
        let at = bytes
            .windows(text.len())
            .position(|window| window == text.as_bytes())
            .unwrap();
        bytes[at..at + text.len()].fill(0xff);
    }
    std::fs::write(&film, bytes).unwrap();
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let (id, _) = item(&h, "Broken Reel").await;
    let list = tracks(&h, &id).await;
    let (status, error) = captions(&h, &h.token, &track_url(&list, "English")).await;
    assert_eq!(status, 500, "{error}");
    let error: Value = serde_json::from_str(&error).unwrap();
    assert_eq!(error["code"], "transcode_error");
    assert!(!error["message"].as_str().unwrap().contains("Broken Reel"));
    // Trying again reads the file again.
    let retry = captions(&h, &h.token, &track_url(&list, "English")).await;
    assert_eq!((retry.0, extractions("Broken Reel")), (500, 2));
    let (status, other) = captions(&h, &h.token, &track_url(&list, "French (Forced)")).await;
    assert_eq!(status, 200);
    assert!(other.contains("Panneau"), "{other}");

    let session = h
        .post("/api/v1/playback/session", session_request(&id, &["mp4"]))
        .await;
    assert_eq!(session["delivery"], "worker_hls");
    assert_eq!(session["subtitles"].as_array().unwrap().len(), 5);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        let (status, playlist) =
            captions(&h, &h.token, session["stream_url"].as_str().unwrap()).await;
        assert_eq!(status, 200, "the conversion stopped: {playlist}");
        if playlist.contains("#EXT-X-ENDLIST") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{playlist}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let output = h
        .worker
        .state
        .transcode_dir
        .join(session["session_id"].as_str().unwrap());
    let captions: Vec<_> = std::fs::read_dir(output)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("vtt"))
        .collect();
    assert!(captions.is_empty(), "{captions:?}");
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_shared_read_per_track_stops_when_nobody_waits() {
    std::fs::write(TOOLS.join("hold"), "").unwrap();
    let media = tempfile::tempdir().unwrap();
    make_film(
        &media
            .path()
            .join("Movies/Held Film (2019)/Held Film (2019).mkv"),
        "Opening line",
    );
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let (id, _) = item(&h, "Held Film").await;
    let list = tracks(&h, &id).await;
    let urls: Vec<_> = list
        .iter()
        .map(|track| format!("{}{}", h.base, track["url"].as_str().unwrap()))
        .collect();
    let ask = |url: &str| {
        let request = h.http.get(url).bearer_auth(&h.token);
        tokio::spawn(async move { request.send().await })
    };
    let until = |what: &'static str, done: Box<dyn Fn() -> bool>| async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(tokio::time::Instant::now() < deadline, "{what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };

    // Two viewers of one track share a read. Another track takes the other slot and the rest wait.
    let mut waiting: Vec<_> = [0, 0, 1].map(|track| ask(&urls[track])).into();
    until("two reads", Box::new(|| extractions("Held Film") == 2)).await;
    waiting.extend([2, 3].map(|track| ask(&urls[track])));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(extractions("Held Film"), 2);
    // Playback does not wait for them.
    assert_eq!(tracks(&h, &id).await.len(), 5);

    // The viewers still queued leave first, so no slot frees up while they count as waiting.
    for request in &waiting[3..] {
        request.abort();
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    for request in &waiting[..3] {
        request.abort();
    }
    let data = h.worker.state.config.data_dir.join("tmp/subtitles");
    until(
        "abandoned reads end and leave nothing behind",
        Box::new(move || {
            std::fs::read_dir(&data).is_ok_and(|mut entries| entries.next().is_none())
        }),
    )
    .await;
    assert_eq!(extractions("Held Film"), 2, "queued reads never started");

    let (first, second) = (ask(&urls[0]), ask(&urls[0]));
    until("the read", Box::new(|| extractions("Held Film") == 3)).await;
    std::fs::remove_file(TOOLS.join("hold")).unwrap();
    for viewer in [first, second] {
        let response = viewer.await.unwrap().unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.text().await.unwrap().contains("Opening line"));
    }
    assert_eq!(extractions("Held Film"), 3);
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn embedded_tracks_follow_the_access_rules_of_their_film() {
    LazyLock::force(&TOOLS);
    let media = tempfile::tempdir().unwrap();
    make_film(
        &media
            .path()
            .join("Movies/Night Shift (2018)/Night Shift (2018).mkv"),
        "Opening line",
    );
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let (id, file) = item(&h, "Night Shift").await;
    let url = track_url(&tracks(&h, &id).await, "English");
    assert_eq!(captions(&h, "expired", &url).await.0, 401);
    // The sidecar route does not serve the film.
    let film = format!("/api/v1/subtitles/{}", file["id"].as_str().unwrap());
    assert_eq!(captions(&h, &h.token, &film).await.0, 404);

    let login = |name: &'static str| {
        h.post(
            "/api/v1/auth/login",
            json!({"username": name, "password": "guest-password", "device_id": "guest-device", "device_name": "Test", "platform": "web"}),
        )
    };
    let guest = h
        .post(
            "/api/v1/admin/users",
            json!({"username": "guest", "display_name": "Guest", "password": "guest-password", "is_admin": false}),
        )
        .await;
    let token = login("guest").await["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(captions(&h, &token, &url).await.0, 403);
    h.put(
        &format!(
            "/api/v1/admin/users/{}/permissions",
            guest["id"].as_str().unwrap()
        ),
        json!({"permissions": [{"library_id": h.library.id, "access_level": "read", "can_delete": false, "can_download": false}]}),
    )
    .await;
    assert_eq!(captions(&h, &token, &url).await.0, 200);

    // A linked playback gets private links, which only work for its own film through the relay.
    let router = build_router(h.worker.state.clone());
    let relayed = |request: Request<Body>| {
        let router = router.clone();
        async move {
            let (mut parts, body) = request.into_parts();
            parts.extensions.insert(ViaRelay);
            let response = router
                .oneshot(Request::from_parts(parts, body))
                .await
                .unwrap();
            let status = response.status().as_u16();
            let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
            (status, String::from_utf8(body.to_vec()).unwrap())
        }
    };
    let get = |url: &str| Request::get(url).body(Body::empty()).unwrap();
    let (status, body) = relayed(
        Request::post("/api/v1/playback/session")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(session_request(&id, &["mkv"]).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let session: Value = serde_json::from_str(&body).unwrap();
    let list = session["subtitles"].as_array().unwrap();
    let private = track_url(list, "French (Forced)");
    assert!(private.contains("/native/"), "{private}");
    // The tunnel carries one request at a time, so an answer never waits for the read.
    let (status, vtt) = loop {
        let (status, body) = relayed(get(&private)).await;
        if status != 202 {
            break (status, body);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(status, 200);
    assert!(vtt.contains("Panneau"), "{vtt}");
    assert_eq!(captions(&h, &token, &private).await.0, 401);
    let (link, _) = private.rsplit_once('/').unwrap();
    let foreign = format!("{link}/{}", prism_core::new_id());
    assert_eq!(relayed(get(&foreign)).await.0, 404);

    // A kids profile that may not see the film may not read its captions either.
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = $1::uuid")
        .bind(&id)
        .execute(h.worker.state.db.pool())
        .await
        .unwrap();
    let profile = h
        .http
        .post(format!("{}/api/v1/me/profiles", h.base))
        .bearer_auth(&token)
        .json(&json!({"name": "Kid", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let switched = h
        .http
        .post(format!("{}/api/v1/me/profiles/select", h.base))
        .bearer_auth(&token)
        .json(&json!({"profile_id": profile["id"]}))
        .send()
        .await
        .unwrap();
    assert!(switched.status().is_success(), "{}", switched.status());
    assert_eq!(captions(&h, &token, &url).await.0, 404);
    assert_ne!(relayed(get(&private)).await.0, 200);
    h.worker.shutdown().await;
}
