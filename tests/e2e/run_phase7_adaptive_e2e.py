"""Play a real worker HLS stream through a bandwidth drop and recovery in Chromium."""

import subprocess
import sys
import time
from array import array
from urllib.parse import urlsplit

sys.dont_write_bytecode = True

from run_phase7_audio_e2e import Api, FILM, VIDEO, attach_meter, hear, run_movie_test, sign_in


DURATION = 60


def movie(media, *, duration=DURATION, gop=None, size="960x540", video="libx264"):
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    path = folder / f"{folder.name}.mp4"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=24",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000", "-t", str(duration),
        "-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", video,
        *(["-preset", "ultrafast"] if video == "libx264" else ["-q:v", "3"]),
        *(["-g", str(gop)] if gop else []),
        "-c:a", "aac", "-disposition:a:0", "0", "-disposition:a:1", "default", str(path),
    ], check=True)
    return path


def check_cast(api, item_id, token):
    receiver = Api(api.base)
    link = api("POST", "/api/v1/cast/links", {
        "item_id": item_id, "receiver": "chromecast", "audio_stream_index": 1,
    }, token=token)
    prefix = urlsplit(link["url"]).path.rsplit("/", 1)[0]
    assets = []

    def fetch(name):
        status, headers, data = receiver("GET", f"{prefix}/{name}", raw=True)
        assert status == 200 and data, (name, status)
        assert (headers.get("cache-control") or headers.get("Cache-Control")) == "no-store"
        assets.append(name)
        return data

    try:
        master = fetch("index.m3u8").decode()
        for variant in ("main", "low"):
            playlist = f"{variant}.m3u8"
            assert playlist in master.splitlines()
            manifest = fetch(playlist).decode()
            init, segment = f"init_{variant}.mp4", f"seg_{variant}_00000.m4s"
            assert f'#EXT-X-MAP:URI="{init}"' in manifest and segment in manifest.splitlines()
            pcm = subprocess.run([
                "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", "pipe:0", "-ss", "0.25", "-t", "1",
                "-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "s16le", "-", "-map", "0:v:0", "-f", "null", "-",
            ], input=fetch(init) + fetch(segment), stdout=subprocess.PIPE, check=True).stdout
            samples = array("h", pcm)
            hz = sum(left <= 0 < right for left, right in zip(samples, samples[1:]))
            assert len(samples) == 48_000 and abs(hz - 440) <= 2, (variant, len(samples), hz)
    finally:
        api("DELETE", f"/api/v1/cast/links/{link['id']}", token=token)
    for name in assets:
        assert receiver("GET", f"{prefix}/{name}", raw=True)[0] == 401, name
    print("[ok] Cast: both qualities decoded track 1 (440 Hz); revocation denied all seven assets")


def adaptive(ctx, item_id):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 2, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": 2_000_000, "pin": None,
    })
    browser, page, token = sign_in(ctx, "adaptive")
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None}, token=token)
    check_cast(api, item_id, token)
    page.reload(wait_until="networkidle")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    network = browser.new_cdp_session(page)
    network.send("Network.enable")
    started = time.monotonic()
    fragments = []
    sessions = []
    opening_playlists = []

    def bandwidth(kbps):
        network.send("Network.emulateNetworkConditions", {
            "offline": False, "latency": 15, "downloadThroughput": kbps * 125, "uploadThroughput": -1,
        })
        print(f"{time.monotonic() - started:.2f}s: {kbps} kbps")

    def observe(response):
        if response.url.endswith("/playback/session"):
            sessions.append(response)
        if not fragments and urlsplit(response.url).path.endswith(("/main.m3u8", "/low.m3u8")):
            opening_playlists.append(response)

    def download(route):
        path = urlsplit(route.request.url).path
        if len(fragments) == 4:
            bandwidth(850)
        if len(fragments) == 9:
            bandwidth(8_000)
        fragments.append(path)
        route.continue_()

    page.on("response", observe)
    page.route("**/transcode/**/*.m4s", download)
    bandwidth(5_000)
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    video.evaluate("""video => {
        video.widths = [];
        video.stalls = [];
        const sample = (_, frame) => {
            if (video.widths.at(-1)?.[1] !== frame.width) video.widths.push([frame.mediaTime, frame.width]);
            video.requestVideoFrameCallback(sample);
        };
        video.requestVideoFrameCallback(sample);
        video.addEventListener('waiting', () => { if (video.widths.length) video.stalls.push(video.currentTime); });
    }""")
    hz = hear(video, 880)
    print(f"{time.monotonic() - started:.2f}s: audio {hz} Hz")
    opening = opening_playlists[-1].text()
    print(f"Segments available at first request: {opening.count('#EXTINF:')}")
    assert opening.count("#EXTINF:") >= 3 or "#EXT-X-ENDLIST" in opening
    session = sessions[-1].json()
    print(session["decision_reason"])
    assert "adaptive" in session["decision_reason"] and "2000 kbps" in session["decision_reason"]
    prefix = f"/api/v1/transcode/{session['session_id']}/"
    for name in ("main.m3u8", "low.m3u8", "init_main.mp4", "init_low.mp4", "seg_main_00000.m4s", "seg_low_00000.m4s"):
        status = api("GET", prefix + name, raw=True)[0]
        assert status == 403, (name, status)
    player = "document.querySelector('video[data-testid=prism-video-element]')"
    page.wait_for_function(f"{player}.currentTime > 14", timeout=60_000)
    assert hear(video, 880)
    page.wait_for_function(f"{player}.currentTime > {DURATION - 3}", timeout=120_000)
    assert hear(video, 880)
    page.wait_for_function(f"{player}.ended", timeout=30_000)
    sizes, stalls, duration = video.evaluate("video => [video.widths, video.stalls, video.duration]")
    print(f"decoded widths: {sizes}, waiting: {stalls}, end: {duration:.3f}s")
    assert not stalls and abs(duration - DURATION) < 0.1
    assert all(path.startswith(prefix) for path in fragments)
    assert any("seg_main_" in path for path in fragments[:4])
    assert any("seg_low_" in path for path in fragments[4:9])
    assert any("seg_main_" in path for path in fragments[9:])
    assert any(position < 8 and width == 960 for position, width in sizes)
    assert any(7.9 < position < 18 and width == 480 for position, width in sizes)
    assert any(position > 17.9 and width == 960 for position, width in sizes)
    with page.expect_response(lambda response: response.request.method == "DELETE" and
                              response.url.endswith(prefix.rstrip("/"))) as stopping:
        page.get_by_test_id("close-player-btn").click()
    assert stopping.value.ok
    browser.close()


if __name__ == "__main__":
    run_movie_test(movie, adaptive)
