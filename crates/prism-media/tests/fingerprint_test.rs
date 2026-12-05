//! Phase 3 Cycle 8: Chromaprint fingerprints survive lossy re-encodes, keyframe perceptual
//! hashes separate re-encoded from different video, and the AcoustID client works against an
//! offline mock that decodes the submitted fingerprint and compares it with its catalog.

use std::path::{Path, PathBuf};

use axum::routing::post;
use axum::{Form, Json, Router};
use prism_media::acoustid::{
    chromaprint_file, decode_fingerprint, fingerprint_similarity, AcoustIdClient,
};
use prism_media::keyframes::{compare_keyframes, hamming, hash_video_keyframes, KEYFRAME_SAMPLES};
use serde_json::{json, Value};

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

/// A deterministic two-voice "melody" whose notes step through pitch classes.
fn melody_expr(step_a: u32, step_b: u32, base: f64) -> String {
    format!(
        "0.35*sin(2*PI*{base}*pow(2,mod(floor(t*3)*{step_a},12)/12)*t)+0.25*sin(2*PI*{b2}*pow(2,mod(floor(t*2)*{step_b},12)/12)*t)",
        b2 = base * 1.5
    )
}

fn make_audio(dir: &Path, name: &str, expr: &str) -> PathBuf {
    let p = dir.join(name);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &format!("aevalsrc='{expr}':s=44100:d=30"),
        "-ac",
        "2",
        "-c:a",
        "pcm_s16le",
        p.to_str().unwrap(),
    ]);
    p
}

fn reencode(src: &Path, dst: &Path, codec_args: &[&str]) -> PathBuf {
    let mut args = vec!["-i", src.to_str().unwrap()];
    args.extend_from_slice(codec_args);
    args.push(dst.to_str().unwrap());
    ffmpeg(&args);
    dst.to_path_buf()
}

#[test]
fn chromaprint_is_stable_across_reencodes_and_separates_different_audio() {
    let dir = tempfile::tempdir().unwrap();
    let original = make_audio(dir.path(), "song.wav", &melody_expr(7, 5, 220.0));
    let other = make_audio(dir.path(), "other.wav", &melody_expr(11, 3, 196.0));
    let mp3 = reencode(
        &original,
        &dir.path().join("song.mp3"),
        &["-c:a", "libmp3lame", "-b:a", "96k"],
    );
    let aac = reencode(
        &original,
        &dir.path().join("song.m4a"),
        &["-c:a", "aac", "-b:a", "64k"],
    );
    let lofi = reencode(
        &original,
        &dir.path().join("song-22k-mono.mp3"),
        &[
            "-ac",
            "1",
            "-ar",
            "22050",
            "-c:a",
            "libmp3lame",
            "-b:a",
            "48k",
        ],
    );
    let flac = reencode(&original, &dir.path().join("song.flac"), &["-c:a", "flac"]);

    let base = chromaprint_file(&original).unwrap();
    assert_eq!(base.duration_secs, 30);
    assert!(base.raw.len() > 200, "{} sub-fingerprints", base.raw.len());
    let (algo, decoded) = decode_fingerprint(&base.encoded).unwrap();
    assert_eq!(
        (algo, decoded.as_slice()),
        (1, base.raw.as_slice()),
        "encoded fingerprint round-trips"
    );

    // Lossless decoding gives the identical fingerprint.
    assert_eq!(chromaprint_file(&flac).unwrap().raw, base.raw);
    for (label, path) in [
        ("mp3 96k", &mp3),
        ("aac 64k", &aac),
        ("mp3 22 kHz mono 48k", &lofi),
    ] {
        let fp = chromaprint_file(path).unwrap();
        let sim = fingerprint_similarity(&base.raw, &fp.raw, 40);
        println!(
            "{label}: similarity {sim:.3}, duration {} s",
            fp.duration_secs
        );
        assert!(
            sim >= 0.85,
            "{label}: re-encode similarity {sim:.3} should be >= 0.85"
        );
        assert!(
            (fp.duration_secs as i64 - 30).abs() <= 1,
            "{label}: duration {}",
            fp.duration_secs
        );
    }
    let different = chromaprint_file(&other).unwrap();
    let sim = fingerprint_similarity(&base.raw, &different.raw, 40);
    println!("different audio: similarity {sim:.3}");
    assert!(
        sim < 0.70,
        "different audio similarity {sim:.3} should be < 0.70"
    );
}

fn make_video(path: &Path, source: &str, extra: &[&str]) {
    let mut args = vec!["-f", "lavfi", "-i", source, "-t", "20"];
    args.extend_from_slice(extra);
    args.push(path.to_str().unwrap());
    ffmpeg(&args);
}

#[tokio::test]
async fn keyframe_hashes_match_reencodes_and_separate_different_video() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("orig.mp4");
    let reenc = dir.path().join("reenc.webm");
    let different = dir.path().join("diff.mp4");
    make_video(
        &original,
        "mandelbrot=size=320x240:rate=25",
        &[
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p",
        ],
    );
    ffmpeg(&[
        "-i",
        original.to_str().unwrap(),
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
        "-g",
        "37",
        reenc.to_str().unwrap(),
    ]);
    make_video(
        &different,
        "testsrc2=size=320x240:rate=25",
        &[
            "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p",
        ],
    );

    let before: Vec<_> = [&original, &reenc, &different]
        .iter()
        .map(|p| std::fs::metadata(p).unwrap().len())
        .collect();
    let a = hash_video_keyframes(&original, 20_000, KEYFRAME_SAMPLES)
        .await
        .unwrap();
    let b = hash_video_keyframes(&reenc, 20_000, KEYFRAME_SAMPLES)
        .await
        .unwrap();
    let c = hash_video_keyframes(&different, 20_000, KEYFRAME_SAMPLES)
        .await
        .unwrap();
    assert!(
        a.len() >= 12 && b.len() >= 12 && c.len() >= 12,
        "informative frames: {} {} {}",
        a.len(),
        b.len(),
        c.len()
    );

    let same = compare_keyframes(&b, &a);
    let diff = compare_keyframes(&c, &a);
    println!("re-encode: {same:?}\ndifferent: {diff:?}");
    assert!(same.confidence() >= 0.9, "re-encode should match: {same:?}");
    assert!(
        same.mean_phash_distance <= 6.0 && same.mean_dhash_distance <= 8.0,
        "{same:?}"
    );
    assert!(
        diff.confidence() <= 0.1,
        "different video should not match: {diff:?}"
    );
    assert!(diff.mean_phash_distance >= 20.0, "{diff:?}");
    // Position-aligned frames agree pairwise.
    for (x, y) in a
        .iter()
        .zip(&b)
        .filter(|(x, y)| x.position_permille == y.position_permille)
    {
        assert!(
            hamming(x.phash, y.phash) <= 12,
            "frame at {}‰",
            x.position_permille
        );
    }
    let after: Vec<_> = [&original, &reenc, &different]
        .iter()
        .map(|p| std::fs::metadata(p).unwrap().len())
        .collect();
    assert_eq!(before, after);
}

#[derive(serde::Deserialize)]
struct LookupForm {
    client: String,
    duration: u32,
    fingerprint: String,
    meta: Option<String>,
}

/// AcoustID mock: rejects unknown API keys, decodes the submitted fingerprint and answers
/// with the catalog recording only when the fingerprint really matches it.
async fn start_mock_acoustid(reference: Vec<u32>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/v2/lookup",
        post(move |Form(f): Form<LookupForm>| {
            let reference = reference.clone();
            async move {
                if f.client != "test-key" {
                    return Json(json!({"status": "error", "error": {"code": 4, "message": "invalid API key"}}));
                }
                assert!(f.meta.unwrap_or_default().contains("recordings"));
                let Ok((_, raw)) = decode_fingerprint(&f.fingerprint) else {
                    return Json(json!({"status": "error", "error": {"code": 3, "message": "invalid fingerprint"}}));
                };
                let sim = fingerprint_similarity(&reference, &raw, 40);
                let results: Vec<Value> = if sim >= 0.85 && (f.duration as i64 - 30).abs() <= 7 {
                    vec![json!({
                        "id": "9ff43b6a-4f16-427c-93c2-92307ca505e0",
                        "score": sim,
                        "recordings": [{
                            "id": "b9ad642e-b012-41c7-b72a-42cf4911f9ff",
                            "title": "Glass Harbor",
                            "duration": 30,
                            "artists": [{"id": "a1", "name": "The Tidelines"}],
                            "releasegroups": [{"id": "rg1", "title": "Low Water", "type": "Album",
                                               "releases": [{"title": "Low Water", "date": {"year": 2017}}]}]
                        }]
                    })]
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
    base
}

#[tokio::test]
async fn acoustid_client_against_mock_service() {
    let dir = tempfile::tempdir().unwrap();
    let original = make_audio(dir.path(), "song.wav", &melody_expr(7, 5, 220.0));
    let other = make_audio(dir.path(), "other.wav", &melody_expr(11, 3, 196.0));
    let mp3 = reencode(
        &original,
        &dir.path().join("untagged.mp3"),
        &["-c:a", "libmp3lame", "-b:a", "96k"],
    );
    let reference = chromaprint_file(&original).unwrap().raw;
    let base = start_mock_acoustid(reference).await;

    let client = AcoustIdClient::new(Some(format!("{base}/")), "test-key");
    assert_eq!(client.base_url(), base);
    let fp = chromaprint_file(&mp3).unwrap();
    let matches = client.lookup(&fp.encoded, fp.duration_secs).await.unwrap();
    assert_eq!(matches.len(), 1);
    let m = &matches[0];
    assert_eq!(m.recording_id, "b9ad642e-b012-41c7-b72a-42cf4911f9ff");
    assert_eq!(m.title, "Glass Harbor");
    assert_eq!(m.artists, ["The Tidelines"]);
    assert_eq!(m.album.as_deref(), Some("Low Water"));
    assert_eq!(m.year, Some(2017));
    assert!(m.score >= 0.85);

    let unrelated = chromaprint_file(&other).unwrap();
    assert!(client
        .lookup(&unrelated.encoded, unrelated.duration_secs)
        .await
        .unwrap()
        .is_empty());

    let bad = AcoustIdClient::new(Some(base), "wrong-key");
    let e = bad
        .lookup(&fp.encoded, fp.duration_secs)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("rejected the API key"), "{e}");
    assert!(e.contains("acoustid.org/new-application"), "{e}");
}
