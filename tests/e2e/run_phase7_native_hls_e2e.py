"""Play worker HLS without a bearer header on a native WebKit media element."""

import os
import subprocess
import sys
import threading
import time
from array import array
from contextlib import contextmanager, suppress
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from player_ui import reveal_video_controls
from run_phase6_web_e2e import go, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import (
    APPLE_HLS, Api, FILM, VIDEO, add_subtitles, choose_captions, expect_captions, on_macos, prepare, run_media_test,
    sign_in,
)
from run_phase7_listen_e2e import SESSION, SONGS, library, tracks
from run_phase7_seek_e2e import close_player, observe_jobs


def media(folder):
    add_subtitles(movie(folder))
    library(folder)


def items(api):
    return prepare(api), tracks(api)[0][0]


def decode(url, frequency):
    # A growing conversion is a film or song, even while FFmpeg treats it
    # as live. Its default start three segments from the end can skip the sample.
    # FFmpeg 9 can skip the opening audio packets of a remux when it discards
    # the interleaved video. Decode both through the end of the sample window.
    result = subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-live_start_index", "0", "-i", url,
        "-map", "0:v?", "-map", "0:a:0", "-t", "1.2", "-f", "null", "-",
        "-map", "0:a:0", "-ss", "0.2", "-t", "1", "-ac", "1", "-ar", "48000", "-f", "s16le", "-",
    ], capture_output=True, timeout=120)
    assert result.returncode == 0, "FFmpeg failed to decode native HLS"
    samples = array("h", result.stdout)
    hz = sum(left <= 0 < right for left, right in zip(samples, samples[1:]))
    assert len(samples) == 48_000 and abs(hz - frequency) <= 3, (len(samples), hz)
    return hz


def capped_profile(api, token):
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": 2_000_000, "pin": None,
    })
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None}, token=token)
    return kids


def setup(ctx):
    browser, page, token = sign_in(ctx, "native-hls")
    page.add_init_script("""for (const name of ['MediaSource', 'ManagedMediaSource', 'WebKitMediaSource']) {
        Object.defineProperty(window, name, { value: undefined });
    }""")
    kids = capped_profile(ctx["api"], token)
    page.reload(wait_until="networkidle")
    return browser, page, token, kids


@contextmanager
def observe_segments(receiver, bandwidth=None):
    segments = []

    class Assets(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            if not self.path.startswith("/api/v1/transcode/") or "/native/" not in self.path:
                self.send_error(404)
                return
            status, headers, data = receiver("GET", self.path, raw=True)
            name = self.path.rsplit("/", 1)[1]
            if name.endswith(".m4s"):
                segments.append(name)
            self.send_response(status)
            for key, value in headers.items():
                if key.lower() in ("content-type", "cache-control", "access-control-allow-origin"):
                    self.send_header(key, value)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            with suppress(BrokenPipeError, ConnectionResetError):
                if not bandwidth or not name.endswith(".m4s"):
                    self.wfile.write(data)
                    return
                rate = bandwidth(name) * 125  # kbps to bytes per second
                start = time.monotonic()
                for offset in range(0, len(data), 8192):
                    chunk = data[offset:offset + 8192]
                    time.sleep(max(0, start + (offset + len(chunk)) / rate - time.monotonic()))
                    self.wfile.write(chunk)

    with ThreadingHTTPServer(("127.0.0.1", 0), Assets) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", segments
        finally:
            server.shutdown()
            thread.join()


# Leave enough playback after the drop for WebKit to refill its forward
# buffer, switch back up and actually present frames at the higher resolution.
ADAPTIVE_SECONDS = 180
SLOW_KBPS = 600


def adaptive_movie(folder):
    return movie(folder, duration=ADAPTIVE_SECONDS)


def adaptive(ctx, film, *, growing=False):
    browser, page, _, _ = setup(ctx)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    sessions, stopped = observe_jobs(page)
    receiver = Api(ctx["api"].base)

    def number(name):
        return int(name.removesuffix(".m4s").rsplit("_", 1)[1])

    def bandwidth(name):
        index = number(name)
        if index < 7:
            return 13_500
        # VideoToolbox writes the high quality at about 600 kbps and the low one
        # at 220. Above that rate WebKit may rightly stay on the high quality.
        # Sustain recovery long enough to measure it. At LAN speed WebKit
        # can finish fetching the low rendition before its next estimate.
        return SLOW_KBPS if index < 17 else 5_100

    with observe_segments(receiver, bandwidth) as (proxy, segments):
        def shape(route):
            response = route.fetch()
            session = response.json()
            assert session["delivery"] == "worker_hls" and "adaptive" in session["decision_reason"]
            path = session["native_hls_url"]
            # With six fragments WebKit can choose the live edge instead of
            # the opening. The completed run isolates the network from FFmpeg.
            for variant in ("main", "low"):
                playlist = urljoin(path, f"{variant}.m3u8")

                def ready():
                    body = receiver("GET", playlist, raw=True)[2]
                    if growing:
                        return body if body.count(b"#EXTINF:") >= 6 else None
                    return body if b"#EXT-X-ENDLIST" in body else None

                manifest = wait_until(ready, 300, f"{variant} playlist")
                assert (b"#EXT-X-ENDLIST" not in manifest) == growing
            session["native_hls_url"] = proxy + path
            route.fulfill(response=response, json=session)

        page.route("**/api/v1/playback/session", shape)
        page.evaluate("""() => {
            window.samples = {frames: [], growing: [], sizes: [], stalls: [], seeks: []};
            document.addEventListener("loadstart", ({target: video}) => {
                if (video.dataset.testid !== "prism-video-element") return;
                video.muted = true;
                video.addEventListener("resize", () => {
                    if (video.videoWidth) samples.sizes.push([video.videoWidth, video.clientWidth, video.clientHeight]);
                });
                const sample = (_, frame) => {
                    if (samples.frames.at(-1)?.[1] !== frame.width) {
                        samples.frames.push([frame.mediaTime, frame.width]);
                        samples.growing.push(!Number.isFinite(video.duration));
                    }
                    video.requestVideoFrameCallback(sample);
                };
                video.requestVideoFrameCallback(sample);
                for (const [name, events] of [["waiting", samples.stalls], ["seeking", samples.seeks]]) {
                    video.addEventListener(name, () => {
                        if (samples.frames.length) events.push(video.currentTime);
                    });
                }
            }, true);
        }""")
        page.get_by_test_id("detail-play-btn").click()
        video = page.get_by_test_id(VIDEO)
        video.wait_for()
        page.wait_for_function("v => v.ended || v.error", arg=video.element_handle(), timeout=(ADAPTIVE_SECONDS + 330) * 1000)
        error, end, samples = video.evaluate("v => [v.error?.code, v.currentTime, samples]")
        print(f"[native] 13500 → {SLOW_KBPS} → 5100 kbps, {samples}, ended at {end:.3f} s")
        assert not error and abs(end - ADAPTIVE_SECONDS) < 0.2 and not samples["stalls"] and not samples["seeks"]
        frames = samples["frames"]
        # On a busy host WebKit may change its mind again later.
        assert [width for _, width in frames[:3]] == [960, 480, 960], (frames, segments)
        sizes = samples["sizes"]
        assert {width for width, _, _ in sizes} == {480, 960}
        assert len({(w, h) for _, w, h in sizes}) == 1 and sizes[0][1] >= 960, sizes
        assert samples["growing"][:3] == [growing] * 3
        assert frames[0][0] < 0.5 and 14 <= frames[1][0] < 34 <= frames[2][0] < 100
        assert number(segments[0]) == 0, segments
        assert any(name.startswith("seg_low_") and bandwidth(name) == SLOW_KBPS for name in segments)
        assert any(name.startswith("seg_main_") and number(name) >= 17 for name in segments)
        page.set_viewport_size({"width": 820, "height": 844})
        close = page.get_by_test_id("close-player-btn").bounding_box()
        track = page.get_by_role("combobox", name="Audio track", exact=True).bounding_box()
        assert abs(close["y"] - track["y"]) < 3 and close["x"] + close["width"] <= 820, (close, track)
        close_player(page, sessions, stopped, 1)
    browser.close()


def short_clip(folder):
    return movie(folder, duration=0.375, video="mpeg4")


def expect_short_end(page, video):
    page.wait_for_function("v => v.ended || v.error", arg=video.element_handle(), timeout=60_000)
    # WebKit may show so short a clip without counting a frame, so look at the last picture.
    state = video.evaluate("""v => {
        const draw = Object.assign(document.createElement("canvas"), {width: 32, height: 18}).getContext("2d");
        draw.drawImage(v, 0, 0, 32, 18);
        const pixels = draw.getImageData(0, 0, 32, 18).data;
        const colors = new Set();
        for (let i = 0; i < pixels.length; i += 4) colors.add(pixels.slice(i, i + 3).map(part => part >> 6).join());
        return [v.ended, v.videoWidth, v.currentTime, colors.size];
    }""")
    assert state[0] and state[1] > 0 and abs(state[2] - 0.375) < 0.08 and state[3] > 8, state
    print(f"[ok] Short HLS reached the end: {state}")


def short_watch(ctx, _film):
    browser, page, _ = sign_in(ctx, "short-watch")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    sessions, stopped = observe_jobs(page)
    page.get_by_test_id("detail-play-btn").click()
    expect_short_end(page, page.get_by_test_id(VIDEO))
    # Chromium builds without H.264 get one format retry.
    assert 1 <= len(sessions) <= 2
    assert all("adaptive" in session.json()["decision_reason"] for session in sessions)
    close_player(page, sessions, stopped, len(sessions))
    browser.close()


def short_conversion(ctx, film):
    """Nine frames are shorter than the HLS muxer's target duration rounding threshold."""
    api = ctx["api"]
    receiver = Api(api.base)
    plays = on_macos("a short conversion in WebKit", APPLE_HLS)
    for video, audio, limit in [("h264", "aac", None), ("h264", "aac", 2_000_000),
                                ("vp9", "opus", 2_000_000), ("h264", "aac", 900_000)]:
        job = api("POST", "/api/v1/playback/session", {
            "item_id": film, "audio_stream_index": 1, "start_position_ms": 0,
            "capabilities": {"containers": ["mp4"], "video_codecs": [video], "audio_codecs": [audio],
                             "supports_s3_direct_decrypt": False, "max_bitrate_bps": limit},
        })
        assert job["delivery"] == "worker_hls"
        native = job["native_hls_url"]
        master = api("GET", job["stream_url"], raw=True)[2].decode()
        variants = ["index"] if limit == 900_000 else ["main", "low"]
        if len(variants) > 1:
            assert [line for line in master.splitlines() if line.endswith(".m3u8")] == ["main.m3u8", "low.m3u8"]
            assert receiver("GET", native, raw=True)[2].decode() == master
        for variant in variants:
            name = variant + ".m3u8"
            playlist = api("GET", urljoin(job["stream_url"], name), raw=True)[2].decode()
            assert "#EXT-X-TARGETDURATION:1" in playlist.splitlines() and "#EXT-X-ENDLIST" in playlist
            assert [float(s[8:].split(",")[0]) for s in playlist.splitlines() if s.startswith("#EXTINF:")] == [0.375]
            segment, = [line for line in playlist.splitlines() if line.endswith(".m4s")]
            code, _, payload = receiver("GET", urljoin(native, segment), raw=True)
            assert code == 200
            rate = len(payload) * 8 / 0.375
            assert limit is None or rate <= limit, rate
            # Decode both streams through the native variant URL. Measure the selected
            # track in the middle, away from AAC/Opus padding at either end.
            result = subprocess.run([
                "ffmpeg", "-v", "error", "-nostdin", "-xerror", "-i", api.base + urljoin(native, name),
                "-map", "0:v:0", "-f", "null", "-", "-map", "0:a:0", "-ss", "0.08", "-t", "0.2",
                "-ac", "1", "-ar", "48000", "-f", "s16le", "-",
            ], capture_output=True, timeout=120)
            assert result.returncode == 0, variant
            samples = array("h", result.stdout)
            cycles = sum(left <= 0 < right for left, right in zip(samples, samples[1:]))
            assert len(samples) == 9600 and abs(cycles - 88) <= 1, (len(samples), cycles)
            print(f"[ok] {variant} {video}/{audio}: {rate:.0f} bps, {cycles * 5} Hz")
        if video == "h264" and plays:
            page = ctx["browser"].new_page()
            page.evaluate("""url => {
                const video = document.createElement("video");
                video.muted = true;
                video.playsInline = true;
                video.crossOrigin = "anonymous";
                document.body.append(video);
                video.src = url;
                return video.play();
            }""", api.base + native)
            expect_short_end(page, page.locator("video"))
            page.close()
        api("DELETE", "/api/v1/transcode/" + job["session_id"])
        assert receiver("GET", native, raw=True)[0] == 404


def native(ctx, prepared):
    film, song = prepared
    api = ctx["api"]
    receiver = Api(api.base)
    browser, page, token, kids = setup(ctx)

    def play(button, test_id, item, frequency):
        with page.expect_response("**/api/v1/playback/session") as response:
            button.click()
        session = response.value.json()
        assert response.value.request.post_data_json["item_id"] == item
        assert session["delivery"] == "worker_hls"
        path = session["native_hls_url"]
        assert "?" not in path and token not in path
        assert receiver("GET", session["stream_url"], raw=True)[0] == 401
        url = api.base + path
        element = page.get_by_test_id(test_id)
        element.wait_for(state="attached")
        page.wait_for_function("id => document.querySelector(`[data-testid='${id}']`)?.src", arg=test_id)
        assert element.evaluate("(media, url) => media.src === url", url)
        if item == film:
            assert "adaptive" in session["decision_reason"]
            assert b"#EXT-X-START:" not in receiver("GET", path, raw=True)[2]
            for variant in ["main", "low"]:
                playlist = urljoin(path, variant + ".m3u8")
                manifest = receiver("GET", playlist, raw=True)[2]
                assert manifest.count(b"#EXT-X-START:") == 1
                assert b"#EXT-X-START:TIME-OFFSET=0.000,PRECISE=YES" in manifest.splitlines()
                decode(api.base + playlist, frequency)
        hz = decode(url, frequency)
        print(f"[ok] FFmpeg decoded {hz} Hz from {session['decision_reason']} without account headers")
        # WebKit briefly exposes the live edge before canplay anchors the
        # movie. Require playback through the opening, not just a clock value.
        page.wait_for_function("""player => player.error || (
            !player.paused && !player.seeking && player.currentTime > 0.3 &&
            player.played.length && player.played.start(0) < 0.2 && player.played.end(0) > 0.3
        )""", arg=element.element_handle(), timeout=60_000)
        state = element.evaluate("media => [media.error?.code, media.readyState, media.currentTime, media.videoWidth]")
        assert not state[0] and state[1] >= 2 and state[2] > 0.3, state
        if item == film:
            assert state[3] > 0, state
        print(f"[ok] native WebKit {test_id}: {state}")
        with page.expect_response(f"**/transcode/{session['session_id']}") as stopped:
            if item == film:
                reveal_video_controls(page)
                page.get_by_test_id("close-player-btn").click()
            else:
                page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
        assert stopped.value.status == 204
        assert receiver("GET", path, raw=True)[0] == 404
        traces = ctx["worker_log"].read_text()
        assert "/native/{token}/{filename}" in traces
        assert path.split("/")[-2] not in traces and token not in traces

    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    play(page.get_by_test_id("detail-play-btn"), VIDEO, film, 880)
    api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": 128_000})
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    button = page.get_by_test_id(f"track-row-{SONGS[0][0]}").get_by_role("button", name="Add to queue")
    play(button, "prism-audio-element", song, 440)
    browser.close()


def timing(ctx, prepared):
    film, song = prepared
    api = ctx["api"]
    receiver = Api(api.base)
    browser, page, token, kids = setup(ctx)
    supplied_without_previews = False
    delayed_start = False

    def delay_open(route):
        nonlocal delayed_start
        response = route.fetch()
        path = response.json()["native_hls_url"].replace("index.m3u8", "main.m3u8")

        def growing():
            manifest = receiver("GET", path, raw=True)[2]
            return manifest if manifest.count(b"#EXTINF") >= 6 else None

        manifest = wait_until(growing, 60, "six segments", 0.1)
        assert b"#EXT-X-ENDLIST" not in manifest
        delayed_start = True
        route.fulfill(response=response)

    def state(element):
        return element.evaluate("""media => [media.currentTime, media.paused, media.playbackRate,
            media.readyState, media.seeking, media.error?.code, media.videoWidth]""")

    def without_previews(route):
        nonlocal supplied_without_previews
        response = route.fetch()
        detail = response.json()
        detail.update(trickplay_vtt_artifact_id=None, trickplay_sprite_artifact_id=None)
        supplied_without_previews = True
        route.fulfill(response=response, json=detail)

    def jump(element, timeline, key, target, paused):
        with page.expect_response(SESSION, timeout=30_000) as replacement:
            timeline.press(key)
        response = replacement.value
        opened = time.monotonic()
        assert response.ok, response.status
        request = response.request.post_data_json
        session = response.json()
        assert session["delivery"] == "worker_hls"
        assert request["item_id"] == (film if element == video else song)
        requested = request["start_position_ms"] or 0
        assert abs(requested - target * 1000) < 100, (requested, target)
        start = session["stream_start_ms"] / 1000
        url = api.base + session["native_hls_url"]

        blank_since = None

        def ready():
            nonlocal blank_since
            current = state(element)
            assert not current[5], current
            if element.evaluate("(media, url) => media.src === url", url) and current[3] >= 2 and not current[4]:
                # WebKit reports the picture size separately and can be ready just before it. A
                # picture that never comes leaves the screen black, so it has to arrive in time.
                if element == video and not current[6]:
                    blank_since = blank_since or time.monotonic()
                    return None
                if paused:
                    assert abs(start + current[0] - target) < 0.15, (start, current)
                    return current
                if current[0] > 0.25:
                    return current

        current = wait_until(ready, 12, f"native {key} seek", 0.05)
        if blank_since:
            print(f"[native] {key}: the picture came {(time.monotonic() - blank_since) * 1000:.0f} ms after ready")
        absolute = start + current[0]
        played = 0 if paused else current[2] * (time.monotonic() - opened)
        assert current[1] == paused and abs(absolute - target) < 0.15 + played, (start, current, played)
        if element == video:
            assert current[2] == 1.25 and current[6] > 0, current
        assert abs(int(timeline.get_attribute("aria-valuenow")) - absolute) <= 1
        print(f"[ok] {key}: {start:.3f} + {current[0]:.3f} = {absolute:.3f} s, paused={paused}")

    page.route(f"**/api/v1/items/{film}", without_previews)
    page.route(SESSION, delay_open, times=1)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    sessions, stopped = observe_jobs(page)
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    # Pause inside the page. By the time a busy host answered, the film would have played on.
    page.wait_for_function("""media => {
        if (media.paused || media.seeking || media.readyState < 2 || !media.played.length ||
            media.played.start(0) >= 0.2 || media.played.end(0) <= 0.25) return false;
        media.pause();
        return true;
    }""", arg=video.element_handle(), timeout=60_000)
    video.evaluate("video => { video.playbackRate = 1.25; }")
    first = state(video)
    assert delayed_start and supplied_without_previews, (delayed_start, supplied_without_previews)
    assert first[0] < 1.5 and first[6] > 0, first
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Opening", 0, 2)
    playlist = urljoin(sessions[0].json()["native_hls_url"], "main.m3u8")
    with observe_segments(receiver) as (proxy, segments):
        hz = decode(proxy + playlist, 880)
        assert segments[:1] == ["seg_main_00000.m4s"], segments
    print(f"[ok] six segments available at startup, playing at {first[0]:.3f} s, first segment {hz} Hz")
    timeline = page.get_by_test_id("trickplay-scrub")
    assert timeline.get_attribute("aria-valuemax") == "60"
    timeline.press("Home")
    wait_until(lambda: state(video)[0] < 0.1 and not state(video)[4], 5, "in-range rewind")
    assert len(sessions) == 1
    jump(video, timeline, "End", 60, True)
    expect_captions(video, "fr", None)
    jump(video, timeline, "ArrowLeft", 55, True)
    expect_captions(video, "fr", "Français: Ending", 0, 2)
    jump(video, timeline, "Home", 0, True)
    expect_captions(video, "fr", "Français: Opening", 0, 2)
    choose_captions(video, "en")
    video.evaluate("video => video.play()")
    jump(video, timeline, "Shift+ArrowRight", 30, False)
    video.evaluate("video => video.pause()")
    position = sessions[-1].json()["stream_start_ms"] + round(state(video)[0] * 1000)
    expect_captions(video, "en", "English: Middle", 0, 32 - sessions[-1].json()["stream_start_ms"] / 1000)
    api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": None})
    with page.expect_response(SESSION, timeout=30_000) as alternate:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("1")
    assert alternate.value.ok, alternate.value.status
    assert abs(alternate.value.request.post_data_json["start_position_ms"] - position) < 5
    session = alternate.value.json()
    start = session["stream_start_ms"]
    assert "remux" in session["decision_reason"] and 0 < start < position - 1000
    wait_until(lambda: video.evaluate("""(media, position) => media.readyState >= 2 && !media.seeking &&
        media.videoWidth > 0 && Math.abs(media.currentTime * 1000 - position) < 100""", position - start),
        12, "seek past the preceding keyframe")
    current = state(video)
    assert current[1] and current[2] == 1.25 and timeline.get_attribute("aria-valuemax") == "60"
    assert abs(int(timeline.get_attribute("aria-valuenow")) - position / 1000) < 1
    expect_captions(video, "en", "English: Middle", 27 - start / 1000, 32 - start / 1000)
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Middle", 27 - start / 1000, 32 - start / 1000)
    print(f"[ok] soundtrack switch: {start} ms keyframe + {current[0]:.3f} s, full timeline without previews")
    close_player(page, sessions, stopped, 6)

    def saved():
        progress = api("GET", f"/api/v1/items/{film}", token=token)["summary"].get("progress") or {}
        if progress.get("selected_audio_stream") == 1 and abs(progress["position_ms"] - position) < 100:
            return progress

    progress = wait_until(saved, 8, "saved native position")
    assert progress["playback_rate"] == 1.25 and abs(progress["percent_complete"] - position / 60000) < 0.01
    print(f"[ok] native video saved at {progress['position_ms']} ms with 1.25x speed")
    api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": 128_000})
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    page.get_by_test_id(f"track-row-{SONGS[0][0]}").get_by_role("button", name="Add to queue").click()
    audio = page.get_by_test_id("prism-audio-element")
    wait_until(lambda: state(audio)[0] > 0.25, 60, "native audio start", 0.05)
    toggle = page.get_by_test_id("mini-player-toggle")
    toggle.click()
    wait_until(lambda: state(audio)[1], 5, "paused audio")
    scrub = page.get_by_test_id("mini-player-scrub")
    assert scrub.get_attribute("aria-valuemax") == "24"
    jump(audio, scrub, "End", 24, True)
    jump(audio, scrub, "ArrowLeft", 19, True)
    resumed = time.monotonic()
    toggle.click()

    def advanced():
        shown, at = page.evaluate("""() => [
            Number(document.querySelector('[data-testid=mini-player-scrub]').getAttribute('aria-valuenow')),
            document.querySelector('[data-testid=prism-audio-element]').currentTime]""")
        return (shown, at) if shown >= 20 else None

    shown, at = wait_until(advanced, 20, "advancing song position", 0.05)
    start = sessions[-1].json()["stream_start_ms"] / 1000
    assert 0.3 < at < 0.1 + time.monotonic() - resumed and abs(start + at - shown) <= 1.5, (start, at, shown)
    jump(audio, scrub, "Home", 0, False)
    with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
        page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
    assert len(sessions) == 10 and sorted(response.json()["session_id"] for response in sessions) == sorted(stopped)
    print(f"[ok] all {len(stopped)} native conversions closed with one slot")
    browser.close()


if __name__ == "__main__":
    native_player = on_macos("quality switches, seeks and private links in WebKit", APPLE_HLS)
    if native_player:
        # Measure the shaped connection before the unthrottled native playback
        # and FFmpeg probes. Keep verbose HTTP tracing for the redaction check.
        run_media_test(adaptive_movie, prepare, adaptive, webkit=True)
        run_media_test(adaptive_movie, prepare, lambda ctx, item: adaptive(ctx, item, growing=True),
                       webkit=True, pace_hls=True)
    os.environ["RUST_LOG"] = "prism_worker_lib=debug,tower_http=debug"
    run_media_test(short_clip, prepare, short_watch)
    run_media_test(short_clip, prepare, short_conversion, webkit=True)
    if native_player:
        run_media_test(media, items, native, webkit=True)
        run_media_test(media, items, timing, webkit=True, pace_hls=True)
