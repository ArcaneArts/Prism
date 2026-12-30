"""Exercise alternate audio in Chromium against the worker's embedded web build."""

import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from struct import iter_unpack

sys.dont_write_bytecode = True

from playwright.sync_api import sync_playwright

from player_ui import reveal_video_controls
from run_phase6_web_e2e import (
    ADMIN_PASSWORD, S3_BUCKET, Api, plain_s3_library, sign_in, sigv4, start_worker, stop_worker, wait_until,
)
from run_phase7_web_e2e import capture


FILM = "Daylight Signal"
VIDEO = "prism-video-element"


APPLE_HLS = "the HLS player WebKit has on Apple systems"


def on_macos(part, needs):
    """Some checks need software these tests only have on macOS. Say what that leaves out elsewhere."""
    if sys.platform == "darwin":
        return True
    print(f"[skipped on {sys.platform}] {part}: needs {needs}")
    return False


def make_movie(media):
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    path = folder / f"{folder.name}.webm"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=320x180:rate=24:duration=24,drawbox=x=0:y=0:w=80:h=80:color=black:t=fill,"
        "drawbox=x=0:y=0:w=80:h=80:color=red:t=fill:enable='between(t,7,8)'",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=24",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000:duration=24",
        "-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "libvpx-vp9", "-g", "48",
        "-deadline", "realtime", "-cpu-used", "8", "-b:v", "240k", "-c:a", "libopus", "-b:a", "48k",
        "-disposition:a:0", "default", "-disposition:a:1", "0", "-metadata:s:a:0", "language=eng",
        "-metadata:s:a:1", "language=fra", "-metadata:s:a:1", "title=Commentary", str(path),
    ], check=True)
    return path


def add_subtitles(clip):
    cues = [(0, 2, "Opening"), (7, 8, "Red"), (27, 32, "Middle"), (54, 57, "Ending")]
    for suffix, lang in [(".en.default.srt", "English"), (".fr.vtt", "Français")]:
        contents = "WEBVTT\n\n" if suffix.endswith("vtt") else ""
        for index, (start, end, name) in enumerate(cues, 1):
            times = f"00:00:{start:02}.000 --> 00:00:{end:02}.000"
            if suffix.endswith("srt"):
                times = times.replace(".", ",")
            contents += f"{index}\n{times}\n{lang}: {name}\n\n"
        clip.with_suffix(suffix).write_text(contents, encoding="utf-8")
    return clip


def make_subtitled_movie(media):
    return add_subtitles(make_movie(media))


def choose_captions(video, language):
    video.evaluate("""(video, lang) => {
        const tracks = [...video.querySelectorAll('track')];
        if (tracks.length !== 2) throw Error('Expected two subtitle files');
        for (const node of tracks) node.track.mode = node.srclang === lang ? 'showing' : 'disabled';
    }""", language)


def expect_captions(video, language, text, start=None, end=None):
    def matched():
        count, showing = video.evaluate("""video => {
            const nodes = [...video.querySelectorAll('track')];
            return [nodes.length, [...video.textTracks].filter(track => track.mode === 'showing')
                .map(track => [track.language, [...(track.activeCues || [])].map(cue =>
                    [cue.text, cue.startTime, cue.endTime]), nodes.find(node => node.track === track)?.readyState])];
        }""")
        assert count == 2, count
        expected = [] if language is None else [language]
        assert [track[0] for track in showing] == expected, showing
        assert all(track[2] == 2 for track in showing), showing
        cues = showing[0][1] if showing else []
        assert [cue[0] for cue in cues] == ([text] if text else []), showing
        if text:
            assert abs(cues[0][1] - start) < 0.01 and abs(cues[0][2] - end) < 0.01, showing
        return True

    wait_until(matched, 20, f"active subtitle: {language} {text}", 0.05)
    print(f"[ok] {language or 'Off'}: {text or 'no active cue'} at {video.evaluate('video => video.currentTime'):.3f} s")


def add_library(api, media, s3_host=None, name="Phase 7 E2E"):
    auth = api("POST", "/api/v1/auth/bootstrap", {
        "setup_token": None, "username": "admin", "display_name": "Admin",
        "password": ADMIN_PASSWORD, "worker_display_name": name,
    })
    api.token = auth["access_token"]
    if s3_host:
        for path in media.rglob("*"):
            if path.is_file():
                key = f"/{S3_BUCKET}/media/{path.relative_to(media).as_posix()}"
                assert sigv4(s3_host, "PUT", key, path.read_bytes()) == 200
        return plain_s3_library(api, s3_host)
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Films", "driver_kind": "local_fs", "storage_connection_id": None,
        "encrypt_s3": False, "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media),
        "access_mode": "read_only", "watch_enabled": False,
    })
    return api("POST", "/api/v1/admin/libraries", {
        "name": "Movies", "content_type": "mixed", "description": None,
        "default_upload_source_id": None, "default_upload_subpath": None,
        "sources": [{"source_id": source["id"], "priority": 0, "include_globs": [],
                     "exclude_globs": [], "allow_uploads": False}],
    })


def prepare(api):
    def ready():
        for movie in api("GET", "/api/v1/watch/home")["recent_movies"]:
            if movie["title"] == FILM:
                detail = api("GET", f"/api/v1/items/{movie['id']}")
                if len(detail["files"][0].get("audio_streams", [])) == 2:
                    return movie["id"]

    return wait_until(ready, 120, "two probed soundtracks")


def attach_meter(video):
    video.evaluate("""async video => {
        const context = new AudioContext();
        await context.resume();
        const meter = context.createAnalyser();
        meter.fftSize = 8192;
        meter.smoothingTimeConstant = 0;
        context.createMediaElementSource(video).connect(meter).connect(context.destination);
        const bins = new Float32Array(meter.frequencyBinCount);
        video.tone = () => {
            meter.getFloatFrequencyData(bins);
            const peak = bins.indexOf(Math.max(...bins));
            return Math.round(peak * context.sampleRate / meter.fftSize);
        };
    }""")


def hear(video, hz):
    def matched():
        measured = video.evaluate("video => video.tone()")
        if abs(measured - hz) > 6:
            raise AssertionError(f"heard {measured} Hz")
        return measured

    return wait_until(matched, 60, f"{hz} Hz in browser output", 0.1)


def started_near(media, start, began):
    """Playback started at `start` some time after `began`, so it can't be further on than that allows."""
    at, rate = media.evaluate("media => [media.currentTime, media.playbackRate]")
    assert start - 0.1 <= at <= start + rate * (time.monotonic() - began) + 0.1, (start, at)
    return at


def check_position(video, target=7.33):
    video.page.wait_for_function("""() => {
        const video = document.querySelector('video[data-testid="prism-video-element"]');
        return video?.readyState >= 2 && !video.seeking && video.videoWidth > 0;
    }""", timeout=60_000)
    state = video.evaluate("""video => {
        const draw = document.createElement('canvas').getContext('2d');
        draw.drawImage(video, 0, 0);
        return [video.paused, video.currentTime, video.duration, ...draw.getImageData(65, 50, 1, 1).data];
    }""")
    paused, position, duration, red, green, blue, _ = state
    assert paused and abs(position - target) < 0.12 and abs(duration - 24) < 0.2, state
    if 7 <= target < 8:
        assert red > 210 and green < 45 and blue < 45, f"wrong frame at {target} s: {state}"
    else:
        assert max(red, green, blue) < 45, f"wrong frame at {target} s: {state}"
    assert video.evaluate("video => video.playbackRate") == 1.25
    return position


def check_layout(page, track):
    def linear(channel):
        value = channel / 255
        return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4

    modal = page.get_by_test_id("video-player-modal")
    capture(page, modal, "soundtrack")
    original = page.viewport_size
    # The native select is transparent. Measure the visible icon against the paused picture.
    icon = track.locator("..").locator("svg")
    track.focus()
    assert track.evaluate("el => getComputedStyle(el.parentElement).boxShadow !== 'none'")
    for theme in ("dark", "light"):
        page.emulate_media(color_scheme=theme, reduced_motion="reduce")
        page.wait_for_function("theme => document.documentElement.dataset.theme === theme", arg=theme)
        pixels = subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-i", "pipe:0", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
        ], input=icon.screenshot(), capture_output=True, check=True).stdout
        light = sorted(0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
                       for r, g, b in iter_unpack("BBB", pixels))
        # Ignore isolated pixels and antialiased edges.
        contrast = (light[len(light) * 9 // 10] + 0.05) / (light[len(light) // 10] + 0.05)
        assert contrast >= 4.5, (theme, contrast)
        print(f"[ok] {theme} audio icon contrast {contrast:.1f}:1")
    for width in (390, 820, 1280, 1920):
        page.set_viewport_size({"width": width, "height": 844})
        track.tap(trial=True)
        for control in (track, page.get_by_test_id("close-player-btn"), page.get_by_test_id(VIDEO)):
            box = control.bounding_box()
            assert box and box["x"] >= 0 and box["x"] + box["width"] <= width + 1, (width, box)
            assert box["y"] >= 0 and box["y"] + box["height"] <= 845, (width, box)
    page.set_viewport_size(original)


def remote_seek(api, title, position_ms):
    player, = api("GET", "/api/v1/playback/players")
    assert not player["current"] and player["title"] == title
    controls = player["controls"]
    assert controls["status"] == "ready"
    reply = api("POST", f"/api/v1/playback/players/{player['player_id']}/command", {
        "revision": controls["revision"], "observed_at_ms": controls["observed_at_ms"],
        "action": {"kind": "seek", "position_ms": position_ms},
    })
    assert reply["status"] == "pending" and reply["revision"] != controls["revision"]


def take_request(page, pending):
    def held_request():
        page.wait_for_timeout(20)
        return pending.pop() if pending else None

    return wait_until(held_request, 5, "held playback request", 0.05)


def growing_playlist(route, count):
    def generated():
        response = route.fetch()
        assert response.ok, response.status
        playlist = response.text()
        if playlist.count("#EXTINF:") >= count:
            return response, playlist

    response, playlist = wait_until(generated, 60, f"{count} generated segments", 0.05)
    assert "#EXT-X-PLAYLIST-TYPE:EVENT" in playlist
    prefix = "#EXTINF:".join(playlist.split("#EXTINF:")[:count + 1]).split("#EXT-X-ENDLIST")[0]
    route.fulfill(response=response, body=prefix)


def check_recovery(api, page, video, track):
    endpoint = "**/api/v1/playback/session"
    retry = page.get_by_role("button", name="Retry playback")
    video.evaluate("video => { video.currentTime = 5.25; }")
    check_position(video, 5.25)
    held = []
    page.route("**/api/v1/transcode/**/seg_00001.m4s*", lambda route: held.append(route), times=1)
    with page.expect_response(endpoint) as opened:
        track.select_option("2")
    session = opened.value.json()
    check_position(video, 5.25)
    fragment = take_request(page, held)
    video.evaluate("video => { video.currentTime = 7.33; }")
    check_position(video)
    api("DELETE", f"/api/v1/transcode/{session['session_id']}")
    with page.expect_response(lambda response: response.url == fragment.request.url) as missing:
        fragment.continue_()
    assert missing.value.status == 404, missing.value.status
    retry.wait_for(timeout=30_000)
    assert "stream ended" in page.get_by_role("alert").inner_text()
    badge = page.get_by_test_id("playback-delivery-badge")
    assert badge.get_attribute("data-reason") == session["decision_reason"]
    assert page.get_by_test_id("watch-party-btn").count() == 0
    capture(page, page.get_by_test_id("video-player-modal"), "stopped")
    page.route("**/api/v1/transcode/**/seg_00001.m4s*", lambda route: held.append(route), times=1)
    playlist = "**/api/v1/transcode/**/index.m3u8*"
    page.route(playlist, lambda route: growing_playlist(route, 4), times=1)
    with page.expect_response(endpoint) as replacement, page.expect_response(playlist) as initial, page.expect_request(
            lambda request: "/transcode/" in request.url and "/seg_" in request.url) as first:
        retry.tap()
    manifest = initial.value.text()
    assert manifest.count("#EXTINF:") == 4 and "#EXT-X-ENDLIST" not in manifest
    assert first.value.url.split("?")[0].endswith("/seg_00000.m4s"), first.value.url.split("?")[0]
    request = replacement.value.request.post_data_json
    assert request["media_file_id"] == session["media_file_id"] and request["audio_stream_index"] == 2
    assert abs(request["start_position_ms"] - 7330) < 120, request["start_position_ms"]
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    print("[ok] stopped HLS after seeking from 5.25 to 7.33 s, retry restored track 2 at 7.33 s")
    fragment = take_request(page, held)
    resumed = time.monotonic()
    video.evaluate("video => video.play()")
    page.wait_for_function("document.querySelector('video[data-testid=prism-video-element]').currentTime > 8.15")
    interrupted = video.evaluate("video => video.currentTime")
    session_id = replacement.value.json()["session_id"]
    with page.expect_response(lambda response: response.request.method == "DELETE" and
                              response.url.endswith(f"/api/v1/transcode/{session_id}")) as stopped:
        fragment.fulfill(status=403, body="forbidden")
    assert stopped.value.ok
    retry.wait_for(timeout=30_000)
    latest = 7.33 + 1.25 * (time.monotonic() - resumed) + 0.1
    assert "no longer have access" in page.get_by_role("alert").inner_text()
    with page.expect_response(endpoint) as restart:
        retry.press("Enter")
    restarted = restart.value.request.post_data_json
    assert restarted["audio_stream_index"] == 2
    assert interrupted - 0.05 <= restarted["start_position_ms"] / 1000 < latest, (restarted["start_position_ms"], latest)
    attach_meter(video)
    heard = hear(video, 880)
    assert video.evaluate("video => !video.paused && video.playbackRate === 1.25")
    print(f"[ok] denied fragment stopped HLS, keyboard retry resumed {heard} Hz at {restarted['start_position_ms']} ms")
    video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
    check_position(video)
    # A lost reachability check reopens the stream once. Keep the file corrupt
    # across that reconnect, until the viewer explicitly retries the repair.
    stream = "**/api/v1/stream/**"
    damaged = set()
    probes = []

    def corrupt_file(route):
        request = route.request
        if request.resource_type == "media":
            damaged.add(request.url)
            route.fulfill(status=200, content_type="video/webm", body=b"not a video")
        elif request.resource_type == "xhr" and request.headers.get("range") == "bytes=0-0":
            probes.append(request.url)
            if len(probes) == 1:
                route.abort("connectionclosed")
            else:
                route.continue_()
        else:
            route.continue_()

    page.route(stream, corrupt_file)
    track.select_option("1")
    retry.wait_for(timeout=30_000)
    assert "decode" in page.get_by_role("alert").inner_text()
    assert len(damaged) == 2 and set(probes) == damaged, (len(damaged), len(probes))
    page.unroute(stream, corrupt_file)
    with page.expect_response(endpoint) as direct:
        retry.tap()
    assert direct.value.request.post_data_json["audio_stream_index"] == 1
    assert abs(direct.value.request.post_data_json["start_position_ms"] - 7330) < 120
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    print("[ok] corrupt direct file across one reconnect, retry restored the original track and frame")


def check_incompatible_hls(page, video, track):
    endpoint = "**/api/v1/playback/session"
    attempts = []
    opened = []
    stopped = []

    def incompatible_worker(route):
        request = route.request.post_data_json
        caps = request["capabilities"]
        attempts.append(request)
        response = route.fetch(post_data={**request, "capabilities": {
            **caps, "max_bitrate_bps": 140000, "video_codecs": ["h264"], "audio_codecs": ["aac"],
        }})
        assert response.ok and "H.264" in response.json()["decision_reason"]
        opened.append(response.json()["session_id"])
        route.fulfill(response=response)

    def record_stop(response):
        if response.request.method == "DELETE" and "/api/v1/transcode/" in response.url and response.status == 204:
            stopped.append(response.url.split("/")[-1])

    def both_stopped():
        page.wait_for_timeout(20)
        return sorted(stopped) == sorted(opened)

    page.on("response", record_stop)
    page.route(endpoint, incompatible_worker, times=2)
    track.select_option("2")
    retry = page.get_by_role("button", name="Retry playback")
    retry.wait_for(timeout=60_000)
    assert "format" in page.get_by_role("alert").inner_text()
    assert len(attempts) == 2 and len(set(opened)) == 2
    wait_until(both_stopped, 5, "both incompatible sessions stopped", 0.05)
    page.remove_listener("response", record_stop)
    first, second = attempts
    assert "h264" in first["capabilities"]["video_codecs"] and "h264" not in second["capabilities"]["video_codecs"]
    assert first["media_file_id"] == second["media_file_id"] and second["audio_stream_index"] == 2
    assert abs(second["start_position_ms"] - 7330) < 120
    with page.expect_response(endpoint) as replacement:
        retry.press("Enter")
    assert replacement.value.request.post_data_json == second
    position = check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    assert track.input_value() == "2"
    print(f"[ok] Two incompatible HLS sessions stopped. Manual retry kept track 2 paused at {position:.3f} s, 1.25x")
    track.select_option("1")
    page.get_by_test_id("playback-delivery-badge").filter(has_text="Worker Direct Play").wait_for(state="attached")
    check_position(video)


def section_audio(ctx, item_id):
    browser_context, page, _ = sign_in(ctx, "tracks", touch=True)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    original = hear(video, 440)
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 7.33; }")
    before = check_position(video)
    expect_captions(video, "en", "English: Red", 7, 8)
    print(f"[ok] original {original} Hz, paused at {before:.3f} s")
    track = page.get_by_role("combobox", name="Audio track", exact=True)
    track.wait_for(timeout=30_000)
    assert track.input_value() == "1"
    labels = track.locator("option").all_inner_texts()
    assert len(labels) == 2 and "English" in labels[0] and "French" in labels[1] and "Commentary" in labels[1], labels
    badge = page.get_by_test_id("playback-delivery-badge")
    # Hold the real MediaSource open notification through the first playlist
    # refresh. hls.js has no decoded timestamps to align the snapshots yet.
    page.evaluate("""() => {
        const add = MediaSource.prototype.addEventListener;
        MediaSource.prototype.addEventListener = function(type, ...args) {
            if (type === 'sourceopen') {
                MediaSource.prototype.addEventListener = add;
                add.call(this, type, event => {
                    event.stopImmediatePropagation();
                    window.releaseSource = () => this.dispatchEvent(new Event('sourceopen'));
                }, {once: true});
            }
            return add.call(this, type, ...args);
        };
    }""")
    playlist = "**/transcode/**/index.m3u8*"
    snapshots = iter([1, 4])
    page.route(playlist, lambda route: growing_playlist(route, next(snapshots)), times=2)
    track.focus()
    # The player asks for the next segment as soon as it has the first playlist.
    with page.expect_response("**/transcode/**/index.m3u8?_HLS_msn=1", timeout=30_000) as refreshed:
        with page.expect_response(playlist) as first, page.expect_response("**/api/v1/playback/session") as pending:
            track.press("f")
        session = pending.value.json()
        assert session["delivery"] == "worker_hls", session["delivery"]
        assert abs(session["stream_start_ms"] - 6000) <= 20, session["stream_start_ms"]
        badge.filter(has_text="Worker HLS").wait_for(state="attached")
        assert first.value.text().count("#EXTINF:") == 1
        page.wait_for_function("typeof window.releaseSource === 'function'")
    assert refreshed.value.text().count("#EXTINF:") == 4
    with page.expect_request("**/transcode/**/seg_*.m4s*") as opening:
        page.evaluate("window.releaseSource()")
    segment = opening.value.url.split("?")[0].rsplit("/", 1)[-1]
    assert segment == "seg_00000.m4s", segment
    after = check_position(video)
    expect_captions(video, "en", "English: Red", 7, 8)
    assert track.input_value() == "2"
    check_layout(page, track)
    video.evaluate("video => video.play()")
    alternate = hear(video, 880)
    print(f"[ok] paused switch to {alternate} Hz at {after:.3f} s, same frame")
    wait_until(lambda: video.evaluate("video => video.currentTime") > 8.5, 5, "alternate advancing")
    reveal_video_controls(page)
    began = time.monotonic()
    playing_at = video.evaluate("video => video.currentTime")
    with page.expect_response(lambda response: response.request.method == "DELETE" and
                              response.url.endswith(f"/api/v1/transcode/{session['session_id']}")) as stopping:
        track.select_option("1")
    assert stopping.value.ok, stopping.value.status
    page.get_by_text("Worker Direct Play", exact=True).wait_for(state="attached")
    restored = hear(video, 440)
    returned = started_near(video, playing_at, began)
    print(f"[ok] playing switch to {restored} Hz at {returned:.3f} s, previous HLS stopped")
    video.evaluate("video => { video.pause(); video.currentTime = 21.45; }")
    check_position(video, 21.45)
    with page.expect_response("**/api/v1/playback/session") as late:
        track.select_option("2")
    assert abs(late.value.json()["stream_start_ms"] - 20000) <= 20
    check_position(video, 21.45)
    with page.expect_response("**/api/v1/playback/session", timeout=30_000) as back:
        video.evaluate("video => { video.currentTime = 7.33; }")
    assert back.value.request.post_data_json["audio_stream_index"] == 2
    resumed = back.value.json()
    assert abs(resumed["stream_start_ms"] - 6000) <= 20
    check_position(video)
    with page.expect_response(lambda response: response.request.method == "DELETE" and
                              response.url.endswith(f"/api/v1/transcode/{resumed['session_id']}")) as closed:
        page.get_by_test_id("close-player-btn").click()
    assert closed.value.ok

    def saved():
        progress = ctx["api"]("GET", f"/api/v1/items/{item_id}")["summary"].get("progress") or {}
        if progress.get("selected_audio_stream") == 2 and abs(progress["position_ms"] - 7330) < 120:
            return progress

    progress = wait_until(saved, 8, "saved position and soundtrack")
    assert progress["playback_rate"] == 1.25 and not progress["completed"], progress
    assert abs(progress["percent_complete"] - 7.33 / 24) < 0.01, progress
    print(f"[ok] rewind from 21.45 s to {progress['position_ms']} ms, track 2, 1.25x, HLS stopped")
    page.set_viewport_size({"width": 390, "height": 844})
    page.get_by_test_id("detail-play-btn").tap()
    track.wait_for()
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 7.33; }")
    check_position(video)
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Red", 7, 8)
    endpoint = "**/api/v1/playback/session"
    page.route(endpoint, lambda route: route.fulfill(status=503, json={"message": "Busy"}), times=1)
    track.select_option("2")
    with page.expect_response(endpoint) as retry:
        page.get_by_role("button", name="Retry playback").tap()
    assert retry.value.request.post_data_json["audio_stream_index"] == 2
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    track.select_option("1")
    badge.filter(has_text="Worker Direct Play").wait_for(state="attached")
    check_position(video)
    check_recovery(ctx["api"], page, video, track)
    if not page.evaluate("""MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"')"""):
        check_incompatible_hls(page, video, track)
    delayed = []
    page.route(endpoint, lambda route: delayed.append(route), times=1)
    track.select_option("2")
    page.get_by_test_id("playback-delivery-badge").wait_for(state="detached")
    route = take_request(page, delayed)
    opened = route.fetch()
    assert opened.ok and opened.json()["delivery"] == "worker_hls"
    late_id = opened.json()["session_id"]
    page.get_by_test_id("close-player-btn").tap()
    modal = page.get_by_test_id("video-player-modal")
    modal.wait_for(state="detached")
    with page.expect_response(lambda response: response.request.method == "DELETE" and
                              response.url.endswith(f"/api/v1/transcode/{late_id}")) as released:
        route.fulfill(response=opened)
    assert released.value.ok
    print("[ok] phone retry kept the track and frame, closing during negotiation stopped late HLS")
    browser_context.close()


# Chromium has --mute-audio. WebKit has no equivalent and would play every test tone on the
# host's speakers. Keep every element natively muted, always, while the page sees the state it
# asked for. Never unmute one because Web Audio captured it: WebKit can play native HLS straight
# to the device regardless. Web Audio still reads a muted element, and its own output ends in a
# gain of zero.
SILENT_WEBKIT = """(() => {
    const media = HTMLMediaElement.prototype;
    const muted = Object.getOwnPropertyDescriptor(media, 'muted');
    const requested = new WeakMap(), sinks = new WeakMap();
    const quiet = element => { if (!muted.get.call(element)) muted.set.call(element, true); };
    Object.defineProperty(media, 'muted', {
        configurable: true, enumerable: true,
        get() { return Boolean(requested.get(this)); },
        set(value) { requested.set(this, Boolean(value)); quiet(this); },
    });
    for (const name of ['play', 'load']) {
        const original = media[name];
        media[name] = function () { quiet(this); return original.apply(this, arguments); };
    }
    const src = Object.getOwnPropertyDescriptor(media, 'src');
    Object.defineProperty(media, 'src', {...src, set(value) { quiet(this); src.set.call(this, value); }});
    for (const name of ['loadstart', 'loadedmetadata', 'play', 'playing', 'volumechange'])
        document.addEventListener(name, event => event.target instanceof HTMLMediaElement && quiet(event.target), true);
    const connect = AudioNode.prototype.connect;
    AudioNode.prototype.connect = function (target, ...rest) {
        if (!(target instanceof AudioDestinationNode)) return connect.call(this, target, ...rest);
        let sink = sinks.get(target);
        if (!sink) {
            sink = target.context.createGain();
            sink.gain.value = 0;
            connect.call(sink, target);
            sinks.set(target, sink);
        }
        connect.call(this, sink, ...rest);
        return target;
    };
    window.nativelyMuted = element => muted.get.call(element);
})()"""


def silence(browser):
    for name in ("new_context", "new_page"):
        create = getattr(browser, name)

        def silent(*args, _create=create, **options):
            opened = _create(*args, **options)
            opened.add_init_script(SILENT_WEBKIT)
            return opened

        setattr(browser, name, silent)
    return browser


def run_media_test(make_fixture, prepare_items, exercise, *, pace_hls=False, webkit=False, s3_host=None, link_ttl=10,
                   after_restart=None, transcode_dir=None, token_ttl=None):
    with tempfile.TemporaryDirectory(prefix="prism-p7-web-", dir=os.environ.get("PRISM_TEST_DATA_DIR")) as tmp:
        root = Path(tmp)
        media = root / "media"
        make_fixture(media)

        def digests():
            return {path: hashlib.sha256(path.read_bytes()).digest() for path in media.rglob("*") if path.is_file()}

        originals = digests()
        env = {key: value for key, value in os.environ.items()
               if key != "DATABASE_URL" and not key.startswith("PRISM_")}
        if transcode_dir is not None:
            env["PRISM_TRANSCODE_TEMP_DIR"] = str(transcode_dir)
        if s3_host and link_ttl is not None:
            env["PRISM_PLAYBACK_LINK_TTL_SECS"] = str(link_ttl)
        if pace_hls:
            wrapper = root / "ffmpeg"
            wrapper.write_text(f"""#!{sys.executable}
import os, sys
binary = {shutil.which('ffmpeg')!r}
args = sys.argv[1:]
if ('-f', 'hls') in zip(args, args[1:]):
    input_index = args.index('-i')
    args[input_index:input_index] = ['-readrate', '1.5']
os.execv(binary, [binary, *args])
""")
            wrapper.chmod(0o700)
            env["PATH"] = f"{root}{os.pathsep}{env['PATH']}"
        for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                        "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
            env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"
        worker, log, base = start_worker(env, root / "worker", root / "worker.log")
        try:
            api = Api(base)
            library = add_library(api, media, s3_host)
            items = prepare_items(api)
            with sync_playwright() as playwright:
                if webkit:
                    browser = silence(playwright.webkit.launch(headless=True))
                else:
                    browser = playwright.chromium.launch(headless=True, args=["--disable-audio-output"])
                ctx = {"base": base, "api": api, "browser": browser, "page_errors": [], "worker_log": root / "worker.log",
                       "library_id": library["id"], "s3_host": s3_host, "worker_pid": worker.pid}
                result = exercise(ctx, items)
                if after_restart is not None:
                    assert not browser.contexts, "Close the first client before restarting the worker"
                    stop_worker(worker, log)
                    assert worker.returncode == 0, worker.returncode
                    restarted_log = root / "restarted.log"
                    if token_ttl is not None:
                        env["PRISM_ACCESS_TOKEN_TTL_SECS"] = str(token_ttl)
                    worker, log, base = start_worker(env, root / "worker", restarted_log)
                    ctx.update(base=base, api=Api(base, api.token), worker_log=restarted_log, worker_pid=worker.pid,
                               worker_env=env)
                    after_restart(ctx, result)
                browser.close()
                assert not ctx["page_errors"], ctx["page_errors"]
        finally:
            if not log.closed:
                stop_worker(worker, log)
        assert worker.returncode == 0, worker.returncode
        assert not any((root / "worker" / "tmp" / "analysis").glob("*")), "analysis copy left after shutdown"
        assert originals and digests() == originals
    print("PHASE 7 PLAYWRIGHT E2E PASSED")


def run_movie_test(make_fixture, exercise, *, pace_hls=False):
    run_media_test(make_fixture, prepare, exercise, pace_hls=pace_hls)


if __name__ == "__main__":
    run_movie_test(make_subtitled_movie, section_audio)
