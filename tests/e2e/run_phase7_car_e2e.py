"""Exercise the native car players with separate companion sessions and one conversion slot."""

import os
import subprocess
import tempfile
from pathlib import Path

from android_live import run_android_live
from run_phase6_web_e2e import ROOT, Api, audio, listen_item, start_worker, stop_worker, wait_until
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


def main():
    env = {key: value for key, value in os.environ.items() if key != "DATABASE_URL" and not key.startswith("PRISM_")}
    for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                    "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
        env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"
    with tempfile.TemporaryDirectory(prefix="prism-car-", dir=os.environ.get("PRISM_TEST_DATA_DIR")) as tmp:
        root = Path(tmp)
        worker, log, base = start_worker(env, root / "worker", root / "worker.log")
        try:
            exercise(Api(base), root / "media", env, root / "position-ms")
        finally:
            stop_worker(worker, log)
        assert worker.returncode == 0, worker.returncode


if __name__ == "__main__":
    main()
