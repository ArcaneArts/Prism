"""Exercise the native car players with separate companion sessions and one conversion slot."""

import argparse
import os
import subprocess
import tempfile
from pathlib import Path

from android_live import run_android_live
from run_phase5_web_e2e import library_bytes
from run_phase6_web_e2e import ROOT, S3_BUCKET, Api, audio, listen_item, sigv4, start_minio, start_worker, stop_worker, wait_until
from run_phase7_audio_e2e import add_library


def exercise(api, media, env, output):
    album = media / "Music" / "West" / "Harbor"
    tags = {"artist": "West", "album": "Harbor"}
    audio(album / "01 Western Reach.mp3", 24, 660, codec=("-c:a", "libmp3lame", "-b:a", "256k"),
          tags={**tags, "title": "Western Reach", "track": "1"})
    audio(album / "02 Tide.mp3", 12, 440, tags={**tags, "title": "Tide", "track": "2"})
    add_library(api, media)
    track = wait_until(lambda: listen_item(api, "track", "Western Reach"), 35, "high bitrate track")["id"]
    direct = wait_until(lambda: listen_item(api, "track", "Tide"), 35, "low bitrate track")["id"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    profile = api("POST", "/api/v1/me/profiles", {
        "name": "Road trip", "is_kids": True, "allow_unrated": True, "max_content_rating": "PG",
        "max_bitrate_bps": 128_000, "avatar": None, "pin": None,
    })
    api("POST", "/api/v1/me/profiles/select", {"profile_id": profile["id"], "pin": None})
    companion = api("POST", "/api/v1/auth/companion", {"device_id": "car-live", "device_name": "Car", "platform": "ios"})
    package = ROOT / "packages/mobile-native/ios/PrismNativeCore"
    subprocess.run([
        "swift", "test", "--package-path", str(package), "--filter", "CarPlaybackLiveTests",
    ], env={**env, "PRISM_LIVE_WORKER_URL": api.base, "PRISM_LIVE_TRACK": track, "PRISM_LIVE_DIRECT_TRACK": direct,
            "PRISM_LIVE_ACCESS_TOKEN": companion["access_token"], "PRISM_LIVE_RESULT": str(output)}, check=True, timeout=150)
    saved = int(output.read_text())
    progress = api("GET", f"/api/v1/items/{track}")["summary"]["progress"]
    assert progress["position_ms"] == saved and not progress["completed"], progress
    assert abs(progress["percent_complete"] - saved / 24_000) < 0.01, progress
    print(f"[ok] CarPlay: direct MP3, 128 kbps cap, {saved} ms saved, rewind, forward, end, stop, revoke")
    android = api("POST", "/api/v1/auth/companion", {
        "device_id": "android-live", "device_name": "Android Auto", "platform": "android",
    })
    root = output.parent
    run_android_live(root, {
        **env, "PRISM_LIVE_WORKER_URL": api.base, "PRISM_LIVE_TRACK": track,
        "PRISM_LIVE_DIRECT_TRACK": direct, "PRISM_LIVE_ACCESS_TOKEN": android["access_token"],
    }, "CarPlaybackLiveTest")
    saved = int((root / "android-position-ms").read_text())
    progress = api("GET", f"/api/v1/items/{track}")["summary"]["progress"]
    assert saved == 6_250 and progress["position_ms"] == saved and not progress["completed"], progress
    assert abs(progress["percent_complete"] - saved / 24_000) < 0.01, progress
    pcm = subprocess.check_output([
        "ffmpeg", "-v", "error", "-xerror", "-i", str(root / "converted.mp4"), "-map", "0:a:0",
        "-ac", "1", "-ar", "16000", "-f", "s16le", "-",
    ], timeout=15)
    assert len(pcm) > 32_000 and any(pcm), len(pcm)
    print(f"[ok] Android Auto: Media3 HLS, {len(pcm) // 2} decoded samples, {saved} ms saved, Next, stop, revoke")


def exercise_s3(api, media, env, root):
    song = media / "Music" / "West" / "Harbor" / "01 Far Shore.mp3"
    audio(song, 150, 510, codec=("-c:a", "libmp3lame", "-b:a", "160k"),
          tags={"title": "Far Shore", "artist": "West", "album": "Harbor", "track": "1"})
    original = song.read_bytes()
    container, port = start_minio(root)
    try:
        host = f"127.0.0.1:{port}"
        wait_until(lambda: sigv4(host, "PUT", f"/{S3_BUCKET}") == 200, 60, "MinIO bucket")
        library = add_library(api, media, host)
        track = wait_until(lambda: listen_item(api, "track", "Far Shore"), 35, "raw S3 track")["id"]
        assert not api("GET", f"/api/v1/items/{track}")["files"][0]["is_encrypted_s3"]
        before = library_bytes(api, library["id"])
        for platform in ("ios", "android"):
            companion = api("POST", "/api/v1/auth/companion", {
                "device_id": f"car-{platform}", "device_name": "Car", "platform": platform,
            })
            result = root / f"{platform}-ranges"
            native = {**env, "PRISM_LIVE_WORKER_URL": api.base, "PRISM_LIVE_ACCESS_TOKEN": companion["access_token"],
                      "PRISM_LIVE_RAW_TRACK": track, "PRISM_LIVE_RESULT": str(result)}
            if platform == "ios":
                subprocess.run(["swift", "test", "--package-path", str(ROOT / "packages/mobile-native/ios/PrismNativeCore"),
                                "--filter", "CarRawPlaybackLiveTests"], env=native, check=True, timeout=150)
            else:
                run_android_live(root, native, "CarS3PlaybackLiveTest.rawTrackAfterExpiry")
            assert result.read_bytes() == original[1024:1088] + original[2500000:2500064]
            assert library_bytes(api, library["id"]) == before, "raw S3 car playback used worker media bytes"
            print(f"[ok] {platform}: raw S3 ranges matched before and after expiry, revoked renewal 502, closed URL 404, zero worker media bytes")
    finally:
        subprocess.run(["docker", "rm", "-f", "-v", container], check=True, stdout=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--s3", action="store_true")
    args = parser.parse_args()
    env = {key: value for key, value in os.environ.items() if key != "DATABASE_URL" and not key.startswith("PRISM_")}
    if args.s3:
        env["PRISM_PLAYBACK_LINK_TTL_SECS"] = "10"
    for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                    "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
        env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"
    with tempfile.TemporaryDirectory(prefix="prism-car-", dir=os.environ.get("PRISM_TEST_DATA_DIR")) as tmp:
        root = Path(tmp)
        worker, log, base = start_worker(env, root / "worker", root / "worker.log")
        try:
            if args.s3:
                exercise_s3(Api(base), root / "media", env, root)
            else:
                exercise(Api(base), root / "media", env, root / "position-ms")
        finally:
            stop_worker(worker, log)
        assert worker.returncode == 0, worker.returncode


if __name__ == "__main__":
    main()
