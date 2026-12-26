"""Check the Apple TV player's timeline and decoded pixels with muted macOS AVPlayer."""

import json
import os
import subprocess
import sys

sys.dont_write_bytecode = True

from run_phase6_web_e2e import ADMIN_PASSWORD, ROOT, sign_in, wait_until
from run_phase7_audio_e2e import FILM, make_movie, run_media_test


def movies(folder):
    # All three versions have a red corner only at 7–8 s. Use separate titles
    # to exercise the actual default delivery decision for each.
    original = make_movie(folder)
    for name, container in [("Early Tide", "mkv"), ("North Star", "mp4")]:
        movie = folder / "Movies" / f"{name} (2024)" / f"{name} (2024).{container}"
        movie.parent.mkdir(parents=True)
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-i", original, "-map", "0:v", "-map", "0:a:0",
            "-c:v", "libx264", "-preset", "ultrafast", "-g", "48", "-sc_threshold", "0", "-c:a", "aac", movie,
        ], check=True)


def prepared(api):
    def ready():
        ids = {m["title"]: m["id"] for m in api("GET", "/api/v1/watch/home")["recent_movies"]}
        if all(name in ids for name in [FILM, "Early Tide", "North Star"]):
            return [ids[FILM], ids["Early Tide"], ids["North Star"]]

    return wait_until(ready, 120, "three films")


def playback(ctx, items):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    for item_id in items:
        api("PUT", f"/api/v1/items/{item_id}/markers/intro", {
            "marker_type": "intro", "start_ms": 7_000, "end_ms": 11_000,
        })
    subprocess.run([
        "swift", "test", "--package-path", str(ROOT / "apps/tv-apple/PrismTVCore"),
        "--filter", "TVPlaybackLiveTests",
    ], env={**os.environ, "PRISM_LIVE_WORKER_URL": api.base, "PRISM_LIVE_ACCESS_TOKEN": api.token,
            "PRISM_LIVE_TV_MOVIES": ",".join(items)}, check=True, timeout=600)

    browser, _, token = sign_in(ctx, "after-tv")
    for item_id in items:
        progress = api("GET", f"/api/v1/items/{item_id}", token=token)["summary"]["progress"]
        assert progress and abs(progress["position_ms"] - 11_000) < 120, progress
        assert abs(progress["percent_complete"] - 11 / 24) < 0.01 and not progress["completed"], progress
        print(f"[ok] Second client read {progress['position_ms']} ms and {progress['percent_complete']:.2%}")
    browser.close()


def long_play(ctx, items):
    """Films and Home on a TV whose access token expires every ten seconds."""
    api = ctx["api"]
    auth = api("POST", "/api/v1/auth/login", {
        "username": "admin", "password": ADMIN_PASSWORD, "device_id": "apple-tv-long-play",
        "device_name": "Apple TV", "platform": "tv",
    })
    assert auth["expires_in_secs"] == 10, auth["expires_in_secs"]
    api("PUT", "/api/v1/admin/settings/transcode", {
        "max_concurrent_transcodes": 2, "hls_segment_duration_secs": 2, "idle_timeout_minutes": 1,
    })
    subprocess.run([
        "swift", "test", "--package-path", str(ROOT / "apps/tv-apple/PrismTVCore"),
        "--filter", "TVLongPlayLiveTests",
    ], env={**os.environ, "PRISM_LIVE_WORKER_URL": api.base, "PRISM_LIVE_TV_AUTH": json.dumps(auth),
            "PRISM_LIVE_TV_MOVIES": ",".join(items), "PRISM_LIVE_TV_IDLE_MINUTES": "1"}, check=True, timeout=900)


if __name__ == "__main__":
    run_media_test(movies, prepared, playback, pace_hls=True)
    run_media_test(movies, prepared, lambda _, items: items, after_restart=long_play, token_ttl=10, pace_hls=True)
