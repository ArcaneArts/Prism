//! Phase 3 Cycle 8: opt-in AcoustID fingerprinting and video keyframe perceptual hashing
//! against a live worker, a mock TMDB and a mock AcoustID service that decodes submitted
//! fingerprints. Asserts both helpers are off by default, that enabling them backfills the
//! library, that suggestions reach Pending (in either arrival order for video), that applying
//! one identifies the file, and that every analysed source file is untouched.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::extract::{Path as AxPath, Query};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use prism_core::{IdentificationState, ItemKind, ProcessingState, WorkerRuntimeConfig};
use prism_media::acoustid::{chromaprint_file, decode_fingerprint, fingerprint_similarity};
use prism_protocol::{
    AuthResponse, IdentifySuggestionsResponse, MediaItemDetailDto, PendingObjectDto, ServerEvent,
};
use prism_worker_lib::PrismWorkerHandle;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

const INITIAL_KEY: &str = "test-key";
const REPLACEMENT_KEY: &str = "replacement-test-key";
const RECORDING_ID: &str = "b9ad642e-b012-41c7-b72a-42cf4911f9ff";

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
        body: Option<Value>,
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
        body: Option<Value>,
    ) -> T {
        let res = self.call(method, token, path, body).await;
        let status = res.status();
        let text = res.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status}");
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
    }
    async fn set_acoustid_key(&self, token: &str, key: &str, base: &str) {
        let settings: Value = self
            .ok(
                Method::PUT,
                token,
                "/api/v1/admin/settings/features",
                Some(json!({"acoustid_api_key": key})),
            )
            .await;
        check_acoustid(&settings, base, !key.is_empty());
    }

    async fn status(&self, method: Method, token: &str, path: &str, body: Option<Value>) -> u16 {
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
        tokio::time::sleep(Duration::from_millis(250)).await;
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

fn ffmpeg(args: &[&str]) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn titled_song(path: &Path, title: &str) {
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=523:duration=8",
        "-metadata",
        &format!("title={title}"),
        "-c:a",
        "libmp3lame",
        "-b:a",
        "64k",
        path.to_str().unwrap(),
    ]);
}

/// A 20 s H.264 "original" from a lavfi source, plus a silent-safe sine audio track.
fn make_original(path: &Path, source: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let sep = if source.contains('=') { ':' } else { '=' };
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &format!("{source}{sep}size=320x240:rate=25"),
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:duration=20",
        "-t",
        "20",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "20",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "64k",
        "-shortest",
        path.to_str().unwrap(),
    ]);
}

/// A smaller, lower-bitrate VP9 re-encode, as a stubborn downloaded copy would be.
fn reencode_video(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    ffmpeg(&[
        "-i",
        src.to_str().unwrap(),
        "-vf",
        "scale=176:132",
        "-c:v",
        "libvpx-vp9",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-b:v",
        "150k",
        "-c:a",
        "libopus",
        "-b:a",
        "32k",
        "-map_metadata",
        "-1",
        dst.to_str().unwrap(),
    ]);
}

fn melody(path: &Path) {
    let expr = "0.35*sin(2*PI*220*pow(2,mod(floor(t*3)*7,12)/12)*t)+0.25*sin(2*PI*330*pow(2,mod(floor(t*2)*5,12)/12)*t)";
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &format!("aevalsrc='{expr}':s=44100:d=30"),
        "-ac",
        "2",
        "-c:a",
        "pcm_s16le",
        path.to_str().unwrap(),
    ]);
}

fn tmdb_movie(id: i64) -> Option<Value> {
    let (title, year) = match id {
        9101 => ("Glacier Run", 2019),
        9102 => ("Lantern Coast", 2018),
        9103 => ("Copper Valley", 2021),
        _ => return None,
    };
    Some(
        json!({"id": id, "title": title, "release_date": format!("{year}-05-01"), "overview": format!("{title} overview"),
                "genres": [], "runtime": 1, "release_dates": {"results": [{"iso_3166_1": "US", "release_dates": [{"certification": "PG"}]}]}}),
    )
}

async fn start_mock_tmdb() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    #[derive(serde::Deserialize)]
    struct Q {
        query: Option<String>,
    }
    let app = Router::new()
        .route(
            "/search/movie",
            get(|Query(q): Query<Q>| async move {
                let term = q.query.unwrap_or_default().to_ascii_lowercase();
                let results: Vec<Value> = [9101, 9102, 9103]
                    .into_iter()
                    .filter_map(tmdb_movie)
                    .filter(|m| m["title"].as_str().unwrap().to_ascii_lowercase() == term.trim())
                    .map(|m| json!({"id": m["id"], "title": m["title"], "release_date": m["release_date"], "overview": m["overview"], "popularity": 5.0}))
                    .collect();
                Json(json!({"results": results}))
            }),
        )
        .route(
            "/movie/{id}",
            get(|AxPath(id): AxPath<i64>| async move { tmdb_movie(id).map(Json).ok_or(axum::http::StatusCode::NOT_FOUND) }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

#[derive(serde::Deserialize)]
struct LookupForm {
    client: String,
    duration: u32,
    fingerprint: String,
}

struct Lookup {
    client: String,
    release: oneshot::Sender<()>,
}

fn check_acoustid(settings: &Value, base: &str, configured: bool) {
    assert_eq!(settings["acoustid_enabled"], true);
    assert!(settings["acoustid_api_key"].is_null(), "key echoed");
    assert_eq!(settings["acoustid_key_configured"], configured);
    assert_eq!(settings["acoustid_base_url"], base);
}

async fn expect_lookup(
    lookups: &mut mpsc::UnboundedReceiver<Lookup>,
    key: &str,
) -> oneshot::Sender<()> {
    let lookup = tokio::time::timeout(Duration::from_secs(60), lookups.recv())
        .await
        .expect("no AcoustID request")
        .expect("AcoustID mock stopped");
    assert!(lookup.client == key, "unexpected AcoustID client");
    lookup.release
}

/// Hold each POST until the test has checked the client. Only matching audio gets a recording.
async fn start_mock_acoustid(reference: Vec<u32>) -> (String, mpsc::UnboundedReceiver<Lookup>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/v2/lookup",
        post(move |Form(f): Form<LookupForm>| {
            let reference = reference.clone();
            let tx = tx.clone();
            async move {
                let (release, held) = oneshot::channel();
                tx.send(Lookup { client: f.client, release }).unwrap();
                held.await.unwrap();
                let Ok((_, raw)) = decode_fingerprint(&f.fingerprint) else {
                    return Json(json!({"status": "error", "error": {"code": 3, "message": "invalid fingerprint"}}));
                };
                let sim = fingerprint_similarity(&reference, &raw, 40);
                let results: Vec<Value> = if sim >= 0.85 && (f.duration as i64 - 30).abs() <= 7 {
                    vec![json!({"id": "9ff43b6a-4f16-427c-93c2-92307ca505e0", "score": sim, "recordings": [{
                        "id": RECORDING_ID, "title": "Glass Harbor", "duration": 30,
                        "artists": [{"id": "a1", "name": "The Tidelines"}],
                        "releasegroups": [{"id": "rg1", "title": "Low Water", "releases": [{"title": "Low Water", "date": {"year": 2017}}]}]
                    }]})]
                } else {
                    vec![]
                };
                Json(json!({"status": "ok", "results": results}))
            }
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, rx)
}

async fn wait_for_audio_jobs(api: &Api, token: &str, count: usize) {
    wait_for("fingerprint_audio jobs done", 60, || async {
        let jobs: Vec<Value> = api.ok(Method::GET, token, "/api/v1/admin/jobs", None).await;
        let audio: Vec<&Value> = jobs
            .iter()
            .filter(|j| j["job_type"] == "fingerprint_audio")
            .collect();
        assert!(audio.iter().all(|j| j["state"] != "failed"));
        (audio.len() == count && audio.iter().all(|j| j["state"] == "succeeded")).then_some(())
    })
    .await;
}

fn pending_named<'a>(p: &'a [PendingObjectDto], name: &str) -> Option<&'a PendingObjectDto> {
    p.iter().find(|o| o.filename == name)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acoustid_and_keyframe_suggestions_identify_stubborn_files() {
    let work = tempfile::tempdir().unwrap();
    let media = work.path().join("media");
    let originals = work.path().join("originals");
    let glacier = media.join("Movies/Glacier Run (2019)/Glacier Run (2019).mp4");
    let lantern = media.join("Movies/Lantern Coast (2018)/Lantern Coast (2018).mp4");
    make_original(&glacier, "mandelbrot");
    make_original(&lantern, "testsrc2");
    reencode_video(&glacier, &media.join("Unsorted/VID_0042.webm"));
    // Copper Valley arrives later, together with its stubborn copy.
    let copper_original: PathBuf = originals.join("Copper Valley (2021).mp4");
    make_original(
        &copper_original,
        "mandelbrot=start_x=-0.5:start_y=0.6:start_scale=2:end_scale=0.02",
    );
    let wav = originals.join("song.wav");
    melody(&wav);
    std::fs::create_dir_all(media.join("Music")).unwrap();
    ffmpeg(&[
        "-i",
        wav.to_str().unwrap(),
        "-map_metadata",
        "-1",
        "-c:a",
        "libmp3lame",
        "-b:a",
        "96k",
        media.join("Music/track01.mp3").to_str().unwrap(),
    ]);
    // Has a title tag but no artist: tagged music is never sent to AcoustID.
    titled_song(&media.join("Music/titled.mp3"), "Titled Song");

    let reference = chromaprint_file(&wav).unwrap().raw;
    let (acoustid, mut lookups) = start_mock_acoustid(reference).await;
    let tmdb = start_mock_tmdb().await;

    let data_dir = tempfile::tempdir().unwrap();
    let mut handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Fingerprint Test".into(),
            tmdb_api_base_url: Some(tmdb),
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
    let mut api = Api {
        http: reqwest::Client::new(),
        base: format!("http://{}", handle.local_addr),
    };
    let admin: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/bootstrap", api.base))
        .json(&json!({"setup_token": null, "username": "alice", "display_name": "Alice", "password": "alice-password", "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a = admin.access_token.clone();
    api.ok::<Value>(
        Method::PUT,
        &a,
        "/api/v1/admin/settings/providers",
        Some(json!({"tmdb_configured": true, "tmdb_api_key": "mock"})),
    )
    .await;
    let bob_user: Value = api
        .ok(Method::POST, &a, "/api/v1/admin/users", Some(json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false})))
        .await;
    let src: Value = api
        .ok(Method::POST, &a, "/api/v1/admin/sources", Some(json!({
            "name": "Media", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": media.to_str().unwrap(),
            "access_mode": "read_only", "watch_enabled": false
        })))
        .await;
    let src_id = src["id"].as_str().unwrap().to_string();
    let mut events = handle.state.events.subscribe();
    let lib: Value = api
        .ok(Method::POST, &a, "/api/v1/admin/libraries", Some(json!({
            "name": "Everything", "content_type": "mixed", "description": null, "default_upload_source_id": null,
            "default_upload_subpath": null,
            "sources": [{"source_id": src_id, "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
        })))
        .await;
    let lib_id = lib["id"].as_str().unwrap().to_string();
    let st = api
        .status(Method::PUT, &a, &format!("/api/v1/admin/users/{}/permissions", bob_user["id"].as_str().unwrap()), Some(json!({"permissions": [
            {"library_id": lib_id, "access_level": "read", "can_delete": false, "can_download": false}
        ]})))
        .await;
    assert!((200..300).contains(&st));
    let bob: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/login", api.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "dev-bob", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let b = bob.access_token.clone();

    // ---- Off by default: ingestion runs, no fingerprinting happens -----------------------------
    // The title can show up in Listen while the source is still being filed. Clients
    // refreshing Pending then need a final notification once the source is ready.
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut titled = None;
        loop {
            match &events.recv().await.unwrap().event {
                ServerEvent::SourceFileDiscovered {
                    filename,
                    source_object_id,
                    ..
                } if filename == "titled.mp3" => titled = Some(*source_object_id),
                ServerEvent::ItemProcessingUpdated {
                    source_object_id,
                    state: ProcessingState::Ready,
                    ..
                } if Some(*source_object_id) == titled => break,
                _ => {}
            }
        }
    })
    .await
    .expect("no ready event for titled.mp3");
    let filed: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
    assert!(
        pending_named(&filed, "titled.mp3").is_none(),
        "ready track is still pending"
    );

    let pending: Vec<PendingObjectDto> = wait_for(
        "VID_0042 uncategorized, 2 movies, generic track pending",
        120,
        || async {
            let p: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
            let movies: Vec<Value> = api
                .ok(
                    Method::GET,
                    &a,
                    &format!("/api/v1/libraries/{lib_id}/items?kind=movie"),
                    None,
                )
                .await;
            let tracks: Vec<Value> = api
                .ok(
                    Method::GET,
                    &a,
                    &format!("/api/v1/libraries/{lib_id}/items?kind=track"),
                    None,
                )
                .await;
            let video = pending_named(&p, "VID_0042.webm")?;
            let song = pending_named(&p, "track01.mp3")?;
            (video.processing_state == ProcessingState::Uncategorized
                && song.processing_state == ProcessingState::Ready
                && movies.len() == 2
                && tracks.len() == 1
                && tracks[0]["title"] == "Titled Song")
                .then_some(p)
        },
    )
    .await;
    let generic = pending_named(&pending, "track01.mp3").unwrap();
    assert_eq!(generic.item_kind, Some(ItemKind::UnclassifiedAudio));
    assert_eq!(generic.suggestion_count, 0);
    assert_eq!(generic.guess_artist, None);
    let original_id = generic.item_id.unwrap();
    assert!(
        pending_named(&pending, "titled.mp3").is_none(),
        "a legitimate title tag is not pending"
    );
    let vid = pending_named(&pending, "VID_0042.webm").unwrap().clone();
    assert_eq!(vid.suggestion_count, 0);
    let settings: Value = api
        .ok(Method::GET, &a, "/api/v1/admin/settings/features", None)
        .await;
    assert_eq!(settings["acoustid_enabled"], false);
    assert_eq!(settings["keyframe_hashing_enabled"], false);
    assert_eq!(settings["intro_detection_enabled"], true);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let jobs: Vec<Value> = api.ok(Method::GET, &a, "/api/v1/admin/jobs", None).await;
    assert!(
        !jobs.iter().any(|j| matches!(
            j["job_type"].as_str(),
            Some("hash_keyframes" | "fingerprint_audio")
        )),
        "no fingerprint jobs while the helpers are off"
    );
    let s: IdentifySuggestionsResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/pending/{}/suggestions", vid.source_object_id),
            None,
        )
        .await;
    assert!(s.suggestions.is_empty() && !s.analysis_pending);
    assert!(lookups.is_empty(), "unexpected AcoustID request");

    // Admin-only settings.
    assert_eq!(
        api.status(Method::GET, &b, "/api/v1/admin/settings/features", None)
            .await,
        403
    );
    assert_eq!(
        api.status(
            Method::PUT,
            &b,
            "/api/v1/admin/settings/features",
            Some(json!({"keyframe_hashing_enabled": true}))
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::PUT,
            &a,
            "/api/v1/admin/settings/features",
            Some(json!({"acoustid_base_url": "not a url"}))
        )
        .await,
        400
    );

    let before = snapshot(&media);

    // ---- Enable both: the existing library is backfilled ---------------------------------------
    let settings: Value = api
        .ok(Method::PUT, &a, "/api/v1/admin/settings/features", Some(json!({
            "acoustid_enabled": true, "acoustid_api_key": INITIAL_KEY, "acoustid_base_url": acoustid,
            "keyframe_hashing_enabled": true
        })))
        .await;
    check_acoustid(&settings, &acoustid, true);
    assert_eq!(settings["keyframe_hashing_enabled"], true);

    // Finish the settings write while the first real lookup is still waiting for its reply.
    let release = expect_lookup(&mut lookups, INITIAL_KEY).await;
    tokio::time::timeout(
        Duration::from_secs(10),
        api.set_acoustid_key(&a, REPLACEMENT_KEY, &acoustid),
    )
    .await
    .expect("rotation blocked on the in-flight lookup");
    release.send(()).unwrap();

    // Wait for every keyframe job (candidate and references) to settle, then read the result.
    let vid_suggestions: IdentifySuggestionsResponse = wait_for(
        "keyframe jobs done with a suggestion for VID_0042",
        120,
        || async {
            let jobs: Vec<Value> = api.ok(Method::GET, &a, "/api/v1/admin/jobs", None).await;
            let failed: Vec<&Value> = jobs
                .iter()
                .filter(|j| j["job_type"] == "hash_keyframes" && j["state"] == "failed")
                .collect();
            assert!(failed.is_empty(), "keyframe jobs failed: {failed:?}");
            let started = jobs.iter().any(|j| j["job_type"] == "hash_keyframes");
            let busy = jobs.iter().any(|j| {
                j["job_type"] == "hash_keyframes"
                    && matches!(j["state"].as_str(), Some("queued" | "running"))
            });
            if !started || busy {
                return None;
            }
            let s: IdentifySuggestionsResponse = api
                .ok(
                    Method::GET,
                    &a,
                    &format!("/api/v1/pending/{}/suggestions", vid.source_object_id),
                    None,
                )
                .await;
            (!s.suggestions.is_empty()).then_some(s)
        },
    )
    .await;
    let top = &vid_suggestions.suggestions[0];
    assert_eq!(top.provider, "keyframe_hash");
    assert_eq!(top.external_id, "tmdb-9101");
    assert_eq!(top.title, "Glacier Run");
    assert_eq!(top.year, Some(2019));
    assert!(top.confidence >= 0.9, "confidence {}", top.confidence);
    assert!(
        top.evidence.contains("keyframes within"),
        "{}",
        top.evidence
    );
    assert!(
        vid_suggestions
            .suggestions
            .iter()
            .all(|s| s.title != "Lantern Coast"),
        "a different video must not be suggested: {:?}",
        vid_suggestions.suggestions
    );

    // Untagged music is flagged into Pending and looked up on AcoustID.
    let track = wait_for(
        "track01 in pending with an AcoustID suggestion",
        120,
        || async {
            let p: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
            pending_named(&p, "track01.mp3")
                .filter(|o| o.suggestion_count > 0)
                .cloned()
        },
    )
    .await;
    let mut audio_jobs = 2;
    wait_for_audio_jobs(&api, &a, audio_jobs).await;
    let p: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
    assert!(
        pending_named(&p, "titled.mp3").is_none(),
        "a titled track is not stubborn"
    );
    let track_s: IdentifySuggestionsResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/pending/{}/suggestions", track.source_object_id),
            None,
        )
        .await;
    let rec = &track_s.suggestions[0];
    assert_eq!(
        (
            rec.provider.as_str(),
            rec.external_id.as_str(),
            rec.title.as_str()
        ),
        ("acoustid", RECORDING_ID, "Glass Harbor")
    );
    assert_eq!(rec.detail.as_deref(), Some("The Tidelines — Low Water"));
    assert_eq!(rec.year, Some(2017));
    // An unnamed file: only the fingerprint speaks for this recording.
    assert!(
        rec.evidence.starts_with("Only the AcoustID fingerprint"),
        "{}",
        rec.evidence
    );
    assert_eq!(track.item_id, Some(original_id));
    assert!(lookups.is_empty(), "unexpected AcoustID request");

    // Explicit analysis reuses the fingerprint but makes a fresh provider request.
    // Check both rotation and clearing immediately and again from the same data directory.
    for key in [REPLACEMENT_KEY, ""] {
        if key.is_empty() {
            api.set_acoustid_key(&a, key, &acoustid).await;
        }
        for restart in [false, true] {
            if restart {
                let config = (*handle.state.config).clone();
                handle.shutdown().await;
                handle = PrismWorkerHandle::start(config, None).await.unwrap();
                api.base = format!("http://{}", handle.local_addr);
                let saved: Value = api
                    .ok(Method::GET, &a, "/api/v1/admin/settings/features", None)
                    .await;
                check_acoustid(&saved, &acoustid, !key.is_empty());
            }
            let request: Value = api
                .ok(
                    Method::POST,
                    &a,
                    "/api/v1/admin/fingerprints/analyze",
                    Some(json!({"source_object_id": track.source_object_id})),
                )
                .await;
            assert_eq!(request["queued"], 1);
            expect_lookup(&mut lookups, key).await.send(()).unwrap();
            audio_jobs += 1;
            wait_for_audio_jobs(&api, &a, audio_jobs).await;
            assert!(lookups.is_empty(), "duplicate AcoustID request");
        }
    }

    // Read-only users see suggestions but cannot apply them; restricted callers get 404.
    let bob_view: IdentifySuggestionsResponse = api
        .ok(
            Method::GET,
            &b,
            &format!("/api/v1/pending/{}/suggestions", track.source_object_id),
            None,
        )
        .await;
    assert_eq!(bob_view.suggestions.len(), track_s.suggestions.len());
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            &format!(
                "/api/v1/pending/{}/suggestions/{}/apply",
                track.source_object_id, rec.id
            ),
            None
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            &format!(
                "/api/v1/pending/{}/suggestions/{}/apply",
                vid.source_object_id, rec.id
            ),
            None
        )
        .await,
        404,
        "a suggestion only applies to its own object"
    );

    // ---- Apply both suggestions ------------------------------------------------------------------
    let applied: Value = api
        .ok(
            Method::POST,
            &a,
            &format!(
                "/api/v1/pending/{}/suggestions/{}/apply",
                vid.source_object_id, top.id
            ),
            None,
        )
        .await;
    let vid_item = applied["item_ids"][0].as_str().unwrap().to_string();
    let d: MediaItemDetailDto = api
        .ok(Method::GET, &a, &format!("/api/v1/items/{vid_item}"), None)
        .await;
    assert_eq!(d.summary.title, "Glacier Run");
    assert_eq!(d.external_ids["tmdb"], "9101");
    assert_eq!(format!("{:?}", d.summary.identification_state), "Manual");

    let applied: Value = api
        .ok(
            Method::POST,
            &a,
            &format!(
                "/api/v1/pending/{}/suggestions/{}/apply",
                track.source_object_id, rec.id
            ),
            None,
        )
        .await;
    let track_item = applied["item_ids"][0].as_str().unwrap().to_string();
    assert_eq!(track_item, original_id.to_string());
    let d: MediaItemDetailDto = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/items/{track_item}"),
            None,
        )
        .await;
    assert_eq!(d.summary.title, "Glass Harbor");
    assert_eq!(d.summary.item_kind, ItemKind::Track);
    assert_eq!(d.summary.identification_state, IdentificationState::Manual);
    assert_eq!(d.external_ids["musicbrainz"], RECORDING_ID);
    let meta = d.track_meta.expect("track meta");
    assert_eq!(meta.artist_name.as_deref(), Some("The Tidelines"));
    assert_eq!(meta.album_name.as_deref(), Some("Low Water"));

    let p: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
    assert!(
        pending_named(&p, "VID_0042.webm").is_none() && pending_named(&p, "track01.mp3").is_none(),
        "{p:?}"
    );
    let s: IdentifySuggestionsResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/pending/{}/suggestions", vid.source_object_id),
            None,
        )
        .await;
    assert!(
        s.suggestions.is_empty(),
        "suggestions are cleared once applied"
    );

    // ---- New arrivals: a stubborn copy and its reference in the same scan (order-independent) ----
    reencode_video(&copper_original, &media.join("Unsorted/VID_0099.webm"));
    titled_song(&media.join("Music/new.mp3"), "New Arrival");
    std::fs::create_dir_all(media.join("Movies/Copper Valley (2021)")).unwrap();
    std::fs::copy(
        &copper_original,
        media.join("Movies/Copper Valley (2021)/Copper Valley (2021).mp4"),
    )
    .unwrap();
    let mut before = before;
    let mut added = snapshot(&media);
    added.retain(|entry| {
        entry.0.contains("Copper Valley")
            || entry.0.contains("VID_0099")
            || entry.0.ends_with("/new.mp3")
    });
    before.extend(added);
    before.sort();
    let st = api
        .status(
            Method::POST,
            &a,
            &format!("/api/v1/admin/sources/{src_id}/scan"),
            None,
        )
        .await;
    assert!((200..300).contains(&st), "scan: {st}");
    let copper = wait_for("keyframe suggestion for VID_0099", 120, || async {
        let p: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
        let o = pending_named(&p, "VID_0099.webm")?.clone();
        let s: IdentifySuggestionsResponse = api
            .ok(
                Method::GET,
                &a,
                &format!("/api/v1/pending/{}/suggestions", o.source_object_id),
                None,
            )
            .await;
        s.suggestions
            .iter()
            .any(|x| x.external_id == "tmdb-9103")
            .then_some(s)
    })
    .await;
    assert!(
        copper
            .suggestions
            .iter()
            .all(|x| x.title != "Glacier Run" && x.title != "Lantern Coast"),
        "{:?}",
        copper.suggestions
    );

    let pool = handle.state.db.pool();
    let arrival = wait_for("new title-only song probed", 60, || async {
        sqlx::query_scalar::<_, uuid::Uuid>(
            "SELECT so.id FROM source_objects so JOIN jobs j ON j.payload->>'source_object_id' = so.id::text
             WHERE so.relative_path = 'Music/new.mp3' AND j.job_type = 'probe_object' AND j.state = 'succeeded'",
        )
        .fetch_optional(pool)
        .await
        .unwrap()
    })
    .await;
    let tracks: Vec<Value> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/libraries/{lib_id}/items?kind=track"),
            None,
        )
        .await;
    assert_eq!(tracks.len(), 3);
    assert!(tracks.iter().any(|song| song["title"] == "New Arrival"));
    let pending: Vec<PendingObjectDto> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
    assert!(pending_named(&pending, "new.mp3").is_none());
    let jobs: Vec<Value> = api.ok(Method::GET, &a, "/api/v1/admin/jobs", None).await;
    assert_eq!(
        jobs.iter()
            .filter(|job| job["job_type"] == "fingerprint_audio")
            .count(),
        audio_jobs
    );
    let request: Value = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/admin/fingerprints/analyze",
            Some(json!({"source_object_id": arrival})),
        )
        .await;
    assert_eq!(request["queued"], 1);
    wait_for_audio_jobs(&api, &a, audio_jobs + 1).await;
    assert!(lookups.is_empty(), "unexpected AcoustID request");

    // Disabling a helper stops new analysis.
    api.ok::<Value>(
        Method::PUT,
        &a,
        "/api/v1/admin/settings/features",
        Some(json!({"keyframe_hashing_enabled": false, "acoustid_enabled": false})),
    )
    .await;
    let queued: Value = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/admin/fingerprints/analyze",
            Some(json!({})),
        )
        .await;
    assert_eq!(queued["queued"], 0);

    // ---- Non-destructive: fingerprinting / hashing never touched a source file -------------------
    assert_eq!(snapshot(&media), before, "source inode/size/mtime changed");
    handle.shutdown().await;
}
