"""Run Prism's desktop adapter with the Rust headless engine in place of the Tauri window."""

import json
import os
import queue
import subprocess
import sys
import threading
import time
from contextlib import contextmanager, suppress
from pathlib import Path

sys.dont_write_bytecode = True

from player_ui import check_contrast, desktop_key
from run_phase7_audio_e2e import (
    FILM, VIDEO, add_subtitles, attach_meter, check_position, expect_captions, hear, make_subtitled_movie, on_macos,
    remote_seek, run_movie_test, sign_in, take_request, wait_until,
)
from run_phase7_adaptive_e2e import movie
from run_phase7_native_hls_e2e import Api, capped_profile, decode, observe_segments
from run_phase7_seek_e2e import close_player, observe_jobs
from run_phase7_web_e2e import capture

DESKTOP = Path(__file__).resolve().parents[2] / "apps/desktop/src-tauri"
SESSION = "**/api/v1/playback/session"
BRIDGE = "the libmpv bridge, which is only built there"
ADAPTER = """
localStorage.setItem('prism.player.engine', 'mpv');
let polling = null;
let active = false;
async function invoke(command, args) {
    if (command === 'update_now_playing') window.nowPlaying = args;
    if (command === 'clear_now_playing') window.nowPlaying = null;
    if (command !== 'events' && !command.startsWith('mpv_')) return false;
    if (command === 'mpv_load') active = true;
    if (command === 'mpv_stop') active = false;
    const {events, result} = await window.nativeCommand({command, ...args});
    for (const detail of events) window.dispatchEvent(new CustomEvent('prism:mpv-event', {detail}));
    if (result.Err) throw Error(result.Err);
    return result.Ok;
}
window.__TAURI_INTERNALS__ = {invoke};
window.nativeEnds = 0;
window.addEventListener('prism:mpv-event', event => {
    if (event.detail.kind !== 'eof') return;
    window.nativeEnds++;
    window.nativeEndedAt = Date.now();
});
const pollTimer = setInterval(async () => {
    if (!active || polling) return;
    polling = invoke('events');
    try { await polling; } finally { polling = null; }
}, 50);
window.stopMpvPolling = async () => {
    clearInterval(pollTimer);
    await polling;
};
"""


@contextmanager
def native_engine(base, *, subtitle_base=None, s3_prefix=None):
    env = os.environ.copy()
    if path := env.get("PRISM_TEST_LIBMPV_PATH"):
        env["PRISM_LIBMPV_PATH"] = path
        if sys.platform == "darwin":
            env.setdefault("DYLD_FALLBACK_LIBRARY_PATH", str(Path(path).parent))
    binary = Path(env.get("CARGO_TARGET_DIR", DESKTOP / "target")) / "debug/examples/mpv_bridge"
    process = subprocess.Popen([binary], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    replies = queue.Queue()

    def read():
        for line in process.stdout:
            replies.put(line)
        replies.put(None)

    reader = threading.Thread(target=read, daemon=True)
    reader.start()

    def send(command):
        if command["command"] == "mpv_load":
            assert command["url"].startswith(base + "/api/v1/") or (s3_prefix and command["url"].startswith(s3_prefix))
            assert all(sub["url"].startswith((subtitle_base or base) + "/api/v1/subtitles/")
                       for sub in command.get("subtitles") or [])
        print(json.dumps(command), file=process.stdin, flush=True)
        reply = replies.get(timeout=60)
        assert reply, "mpv_bridge exited before replying"
        return json.loads(reply)

    try:
        yield send
    finally:
        with suppress(BrokenPipeError):
            process.stdin.close()
        try:
            process.wait(timeout=30)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            raise
        reader.join(timeout=30)
        process.stdout.close()
        assert process.returncode == 0, process.returncode


def desktop(ctx, send, *, capped=False):
    browser, page, token = sign_in(ctx, "mpv")
    kids = capped_profile(ctx["api"], token) if capped else None
    page.expose_function("nativeCommand", send)
    page.add_init_script(ADAPTER)
    page.reload(wait_until="networkidle")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    return browser, page, token, kids


def marker(api, item_id, kind, start, end):
    api("PUT", f"/api/v1/items/{item_id}/markers/{kind}", {
        "marker_type": kind, "start_ms": start, "end_ms": end,
    })


def edit_intro(page, api, item_id):
    button = page.get_by_test_id("skip-intro-btn")
    assert button.get_attribute("data-target-ms", timeout=30_000) == "5500"
    pending = []
    path = f"**/api/v1/items/{item_id}/markers"
    page.route(path, lambda route: pending.append((route, route.fetch())), times=1)
    marker(api, item_id, "intro", 0, 6500)
    request, stale = take_request(page, pending)
    assert any(entry["end_ms"] == 6500 for entry in stale.json())
    marker(api, item_id, "intro", 0, 7330)
    wait_until(lambda: button.get_attribute("data-target-ms") == "7330", 5, "new intro end")
    with page.expect_response(path):
        request.fulfill(response=stale)
    page.wait_for_timeout(150)
    assert button.get_attribute("data-target-ms") == "7330"
    button.press("Space")
    button.wait_for(state="detached", timeout=30_000)


def markers(ctx, item_id):
    api = ctx["api"]
    marker(api, item_id, "recap", 0, 3000)
    marker(api, item_id, "intro", 0, 5500)
    marker(api, item_id, "preview", 7000, 11000)
    marker(api, item_id, "credits", 12000, 19000)
    positions = []

    def invoke(command):
        result = send(command)
        positions.extend(event["position_ms"] for event in result["events"] if event["kind"] == "position")
        return result

    with native_engine(api.base) as send:
        browser, page, token, _ = desktop(ctx, invoke)
        stage = page.get_by_test_id("mpv-stage")
        toggle = page.get_by_test_id("mpv-play-toggle")
        timeline = page.get_by_test_id("mpv-seek")

        def landed(target):
            wait_until(lambda: abs(int(stage.get_attribute("data-position-ms")) - target) < 100 and
                       positions and abs(positions[-1] - target) < 100, 5, f"mpv frame at {target}", 0.05)
            assert toggle.get_attribute("aria-label") == "Play"

        with page.expect_response(SESSION) as opened:
            page.get_by_test_id("detail-play-btn").click()
        assert opened.value.json()["delivery"] == "worker_stream"
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) > 200, 60, "playing recap", 0.05)
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "paused")
        page.wait_for_function("title => window.nowPlaying?.title === title && !nowPlaying.playing",
                               arg=FILM, timeout=30_000)
        desktop_key(page, "seek", positionMs=1500)
        landed(1500)
        desktop_key(page, "seekBy", deltaMs=-500)
        landed(1000)
        page.wait_for_function("Math.abs(nowPlaying.positionMs - 1000) < 100", timeout=30_000)
        desktop_key(page, "toggle")
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) > 1200, 3, "mpv resumed from media key")
        desktop_key(page, "stop")
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "mpv stopped at current frame")
        print("[ok] Desktop controls sought to 1500 and 1000 ms in mpv, resumed and paused")
        page.get_by_test_id("skip-recap-btn").click(timeout=30_000)
        landed(3000)
        button = page.get_by_test_id("skip-intro-btn")
        capture(page, page.get_by_test_id("video-player-modal"), "mpv-skip")
        menus = [page.get_by_test_id(f"mpv-{kind}-select") for kind in ("audio", "subtitle", "rate")]
        check_contrast(page, menus)
        for width in (390, 820, 1280, 1920):
            page.set_viewport_size({"width": width, "height": 844})
            button.click(trial=True, timeout=30_000)
            box = button.bounding_box()
            assert box["y"] + box["height"] <= stage.bounding_box()["y"], (width, box)
            for menu in menus:
                box = menu.bounding_box()
                assert box and 0 <= box["x"] <= width - box["width"] and 0 <= box["y"] <= 844 - box["height"], (width, box)
        edit_intro(page, api, item_id)
        landed(7330)

        def visible_seek():
            players = api("GET", "/api/v1/playback/players")
            return (len(players) == 1 and players[0]["title"] == FILM and not players[0]["current"]
                    and players[0]["playback"]["state"] == "paused"
                    and abs(players[0]["playback"]["position_ms"] - 7330) < 100)

        wait_until(visible_seek, 5, "remote mpv position after skip")
        print(f"[ok] mpv paused, recap before intro, Space reached edited end at {positions[-1]} ms")
        page.get_by_test_id("skip-preview-btn").click()
        landed(11000)
        page.get_by_test_id("auto-skip-credits-toggle").check()
        wait_until(lambda: api("GET", "/api/v1/me/preferences/playback", token=token)["auto_skip_credits"],
                   5, "saved credits preference")
        timeline.press("ArrowRight")
        landed(19000)
        assert page.get_by_test_id("auto-skip-notice").inner_text() == "Skipped credits"
        timeline.press("ArrowLeft")
        landed(14000)
        page.get_by_test_id("skip-credits-btn").wait_for(timeout=30_000)
        remote_seek(api, FILM, 8400)
        landed(8400)
        print(f"[ok] Second sign-in sought paused native player to {positions[-1]} ms")
        page.get_by_test_id("close-player-btn").click()
        wait_until(lambda: not api("GET", "/api/v1/playback/players"), 5, "mpv player withdrawn")
        print("[ok] mpv preview, automatic credits, manual skip available after rewinding to 14 s")
        browser.close()

    marker(api, item_id, "intro", 0, 5500)
    wait_until(lambda: api("GET", f"/api/v1/items/{item_id}").get("trickplay_vtt_artifact_id"), 120, "trickplay")
    browser, page, _ = sign_in(ctx, "browser-skip", touch=True)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    page.wait_for_function("document.querySelector('video')?.readyState >= 2")
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 3.5; }")
    check_position(video, 3.5)
    edit_intro(page, api, item_id)
    print(f"[ok] Chromium decoded the edited intro end at {check_position(video):.3f} s")
    timeline = page.get_by_test_id("trickplay-scrub")
    button = page.get_by_test_id("skip-intro-btn")
    for width in (390, 820, 1280, 1920):
        page.set_viewport_size({"width": width, "height": 844})
        bar = timeline.bounding_box()
        timeline.tap(position={"x": bar["width"] * 3.5 / 24, "y": bar["height"] / 2})
        check_position(video, 3.5)
        button.wait_for(timeout=30_000)
        if width == 390:
            capture(page, page.get_by_test_id("video-player-modal"), "browser-skip")
        box = button.bounding_box()
        assert box["y"] + box["height"] <= bar["y"], (width, box, bar)
        button.tap(timeout=30_000)
        print(f"[ok] {width}px touch: timeline to 3.5 s, Skip Intro to {check_position(video):.3f} s")
    page.get_by_test_id("close-player-btn").click()
    browser.close()


def skip_conversion(ctx, item_id):
    api = ctx["api"]
    marker(api, item_id, "intro", 0, 30000)
    marker(api, item_id, "preview", 29000, 47000)
    clocks = []

    def invoke(command):
        if command["command"] == "mpv_load":
            clocks.append((command["streamStartMs"], []))
        result = send(command)
        clocks[-1][1].extend(event["position_ms"] for event in result["events"] if event["kind"] == "position")
        return result

    with native_engine(api.base) as send:
        browser, page, _, _ = desktop(ctx, invoke, capped=True)
        sessions, stopped = observe_jobs(page)
        stage = page.get_by_test_id("mpv-stage")
        toggle = page.get_by_test_id("mpv-play-toggle")

        def position():
            return int(stage.get_attribute("data-position-ms", timeout=5000))

        def at_offset(target):
            wait_until(lambda: abs(position() - target) < 100 and clocks[-1][0] == target and
                       clocks[-1][1] and clocks[-1][1][-1] < 100, 60, f"conversion at {target}", 0.05)
            assert toggle.get_attribute("aria-label") == "Play"

        page.get_by_test_id("detail-play-btn").click()
        wait_until(lambda: position() > 200, 60, "playing intro")
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "paused")
        page.get_by_test_id("auto-skip-intro-toggle").check()
        at_offset(30000)
        page.get_by_test_id("skip-preview-btn").click(timeout=30_000)
        at_offset(47000)
        page.get_by_test_id("mpv-seek").press("Home")
        at_offset(0)
        page.get_by_test_id("skip-intro-btn").wait_for(timeout=30_000)
        assert [offset for offset, _ in clocks] == [0, 30000, 47000, 0]
        close_player(page, sessions, stopped, 4)
        print("[ok] automatic intro and manual preview reopened at 30 and 47 s, paused rewind stayed at zero")
        browser.close()


def replay(page, api, item_id, token, duration, track):
    toggle = page.get_by_test_id("mpv-play-toggle")
    saves = []
    page.on("request", lambda request: saves.append(request) if request.url.endswith(f"/progress/{item_id}") else None)
    page.wait_for_function("window.nativeEnds === 1", timeout=60_000)
    wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "mpv paused at EOF")

    def completed():
        progress = api("GET", f"/api/v1/items/{item_id}", token=token)["summary"].get("progress") or {}
        return progress if progress.get("completed") and progress["percent_complete"] > 0.99 else None

    progress = wait_until(completed, 20, "completion without closing the player")
    # The player also saves every 5 s, so the end itself must have sent one.
    ended = page.evaluate("window.nativeEndedAt")
    wait_until(lambda: page.wait_for_timeout(20) or
               any(-100 < request.timing["startTime"] - ended < 2000 for request in saves),
               20, "a save sent at the end", interval_s=0)
    assert abs(progress["position_ms"] - duration) < 220 and progress["selected_audio_stream"] == track, progress
    assert progress["playback_rate"] == 1.25
    toggle.click()
    page.wait_for_function("""() => {
        const at = Number(document.querySelector('[data-testid=mpv-stage]')?.dataset.positionMs);
        return at > 250 && at < 2000;
    }""", timeout=60_000)
    assert toggle.get_attribute("aria-label") == "Pause" and page.evaluate("window.nativeEnds") == 1
    assert page.get_by_test_id("mpv-rate-select").input_value() == "1.25"
    print(f"[ok] mpv finished at {progress['position_ms']} ms and replayed at 1.25x, track {track}")


def recovery(ctx, item_id):
    failure = None
    loads = 0
    stops = 0

    def invoke(command):
        nonlocal failure, loads, stops
        if command["command"] == "mpv_stop":
            stops += 1
        if command["command"] == "mpv_load":
            loads += 1
            if loads == 1:
                reply = send({**command, "url": ctx["base"] + "/api/v1/missing.mkv"})
                assert "Ok" in reply["result"]

                def failed():
                    reply["events"].extend(send({"command": "events"})["events"])
                    return next((event for event in reply["events"] if event["kind"] == "playback_error"), None)

                failure = wait_until(failed, 6, "libmpv to report the missing media", 0.05)
                return reply
        return send(command)

    with native_engine(ctx["base"]) as send:
        browser, page, token, _ = desktop(ctx, invoke)
        sessions, stopped = observe_jobs(page)
        play = page.get_by_test_id("detail-play-btn")
        play.click()
        fallback = page.get_by_test_id("mpv-fallback-error")
        fallback.wait_for(timeout=60_000)
        assert failure and failure["message"] == fallback.inner_text() and token not in failure["message"]
        video = page.get_by_test_id(VIDEO)
        page.wait_for_function("document.querySelector('video')?.currentTime > 0.25")
        assert loads == 1 and stops == 1 and len(sessions) == 2
        assert sessions[0].json()["media_file_id"] == sessions[1].request.post_data_json["media_file_id"]
        print(f"[ok] real native load failed before invoke returned: {failure['message']}; HTML5 advanced")
        page.get_by_test_id("close-player-btn").click()
        page.get_by_test_id("video-player-modal").wait_for(state="detached")
        play.click()
        stage = page.get_by_test_id("mpv-stage")
        stage.wait_for()
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) >= 250, 60, "native video advancing")
        assert abs(int(stage.get_attribute("data-duration-ms")) - 24000) < 100
        toggle = page.get_by_test_id("mpv-play-toggle")
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "mpv paused")
        page.get_by_test_id("mpv-rate-select").select_option("1.25")
        audio = page.get_by_test_id("mpv-audio-select")
        audio.select_option("2")
        wait_until(lambda: audio.input_value() == "2", 5, "native commentary selected")
        subtitles = page.get_by_test_id("mpv-subtitle-select")
        french = subtitles.locator("option").filter(has_text="French").get_attribute("value")
        subtitles.select_option(french)
        wait_until(lambda: subtitles.input_value() == french, 5, "French subtitles in mpv")
        scrub = page.get_by_test_id("mpv-seek")
        box = scrub.bounding_box()
        scrub.click(position={"x": box["width"] * 22.5 / 24, "y": box["height"] / 2})
        toggle.click()
        replay(page, ctx["api"], item_id, token, 24000, 2)
        assert audio.input_value() == "2" and loads == 2 and stops == 1
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "paused after replay")
        scrub.click(position={"x": box["width"] * 7.33 / 24, "y": box["height"] / 2})

        def saved():
            stage.wait_for()
            progress = ctx["api"]("GET", f"/api/v1/items/{item_id}", token=token)["summary"].get("progress") or {}
            if abs(progress.get("position_ms", 0) - 7330) < 120:
                return progress

        progress = wait_until(saved, 9, "native progress saved")
        assert not progress["completed"] and progress["playback_rate"] == 1.25 and progress["selected_audio_stream"] == 2, progress
        print(f"[ok] real mpv saved commentary at {progress['position_ms']} ms, paused at 1.25x")
        with page.expect_response(SESSION, timeout=30_000) as replacement:
            page.evaluate("detail => window.dispatchEvent(new CustomEvent('prism:mpv-event', {detail}))", failure)
        request = replacement.value.request.post_data_json
        assert request["item_id"] == item_id and request["media_file_id"] == sessions[2].json()["media_file_id"]
        assert request["audio_stream_index"] == 2 and abs(request["start_position_ms"] - 7330) < 120
        assert replacement.value.json()["delivery"] == "worker_hls"
        position = check_position(video)
        expect_captions(video, "fr", "Français: Red", 7, 8)
        attach_meter(video)
        video.evaluate("video => video.play()")
        tone = hear(video, 880)
        with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
            page.get_by_test_id("close-player-btn").click()
        assert loads == 2 and stops == 2 and len(sessions) == 4
        assert stopped == [replacement.value.json()["session_id"]]
        print(f"[ok] replayed fatal event: browser kept red frame at {position:.3f} s, 1.25x and {tone} Hz; one retry")
        browser.close()


def subtitled_movie(media):
    return add_subtitles(movie(media))


def saved_remux(api, item_id, token, target, duration):
    def saved():
        progress = api("GET", f"/api/v1/items/{item_id}", token=token)["summary"].get("progress") or {}
        if progress.get("selected_audio_stream") == 1 and abs(progress["position_ms"] - target) < 120:
            return progress

    progress = wait_until(saved, 8, "mpv saved file position")
    assert progress["playback_rate"] == 1.25 and abs(progress["percent_complete"] - target / duration) < 0.01
    return progress["position_ms"]


def conversion(ctx, item_id):
    api = ctx["api"]
    receiver = Api(api.base)
    loads = []
    offsets = []
    positions = []
    stop_before_open = False

    def invoke(command):
        if command["command"] == "mpv_load":
            assert command["url"].startswith(api.base + "/api/v1/transcode/")
            path = command["url"][len(api.base):]
            if stop_before_open:
                job = path.split("/")[4]
                assert api("DELETE", f"/api/v1/transcode/{job}", token=token, raw=True)[0] == 204
            if not loads:
                variant = path.replace("index.m3u8", "main.m3u8")

                def growing():
                    manifest = receiver("GET", variant, raw=True)[2]
                    return manifest if manifest.count(b"#EXTINF") >= 6 else None

                assert b"#EXT-X-ENDLIST" not in wait_until(growing, 60, "six segments", 0.1)
            loads.append(command["startPositionMs"] or 0)
            offsets.append(command.get("streamStartMs") or 0)
            subtitles = sorted(command["subtitles"], key=lambda sub: sub["lang"], reverse=len(loads) % 2 == 0)
            assert len(subtitles) == 2
            command = {**command, "url": proxy + path, "subtitles": subtitles}
            positions.clear()
        result = send(command)
        positions.extend(event["position_ms"] for event in result["events"] if event["kind"] == "position")
        return result

    with observe_segments(receiver) as (proxy, segments), native_engine(proxy, subtitle_base=api.base) as send:
        browser, page, token, kids = desktop(ctx, invoke, capped=True)
        sessions, stopped = observe_jobs(page)
        played = time.monotonic()
        page.get_by_test_id("detail-play-btn").click()
        stage = page.get_by_test_id("mpv-stage")
        stage.wait_for(timeout=60_000)
        toggle = page.get_by_test_id("mpv-play-toggle")
        timeline = page.get_by_test_id("mpv-seek")
        track = page.get_by_role("combobox", name="Audio track", exact=True)
        subs = page.get_by_test_id("mpv-subtitle-select")

        def selected(label):
            wait_until(lambda: subs.locator("option:checked").inner_text(timeout=2000).startswith(label),
                       5, f"selected subtitle: {label}")

        def pick(label):
            option = subs.locator("option").filter(has_text=label)
            subs.select_option(option.get_attribute("value"))
            selected(label)

        rate = page.get_by_test_id("mpv-rate-select")

        def position():
            return int(stage.get_attribute("data-position-ms", timeout=5000))

        wait_until(lambda: position() > 250, 60, "converted playback")
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "paused")
        print(f"[mpv] first={positions[0]} ms, asset={segments[0]}, duration={stage.get_attribute('data-duration-ms')} ms, "
              f"audio pickers: worker={track.count()}, native={page.get_by_test_id('mpv-audio-select').count()}")
        assert 0 <= positions[0] < 500 and position() - positions[0] < 1000 * (time.monotonic() - played) + 100
        assert segments[0].endswith("_00000.m4s"), segments[:4]
        assert timeline.get_attribute("aria-valuemax") == "60"
        assert track.input_value() == "2" and not page.get_by_test_id("mpv-audio-select").count()
        pick("French")
        assert subs.input_value() == "2"
        rate.select_option("1.25")
        wait_until(lambda: rate.input_value() == "1.25", 5, "rate")
        target = position() + 30_000
        with page.expect_response(SESSION, timeout=30_000) as replacement:
            timeline.press("Shift+ArrowRight")
        session = replacement.value.json()
        assert abs(session["stream_start_ms"] - target) < 100
        wait_until(lambda: abs(position() - target) < 120 and len(loads) == 2 and positions, 60, "paused far seek")
        assert loads[-1] == 0 and positions[0] < 120, (loads, positions[:4])
        selected("French")
        assert subs.input_value() == "1" and offsets[-1] == session["stream_start_ms"]
        pick("Subtitles off")
        assert toggle.get_attribute("aria-label") == "Play" and rate.input_value() == "1.25"
        print(f"[ok] mpv seek to {position()} ms, native clock starts at {positions[0]} ms")
        toggle.click()
        wait_until(lambda: position() > target + 200, 8, "play after paused seek")
        with page.expect_response(SESSION, timeout=30_000) as rewind:
            timeline.press("Home")
        assert rewind.value.json()["stream_start_ms"] == 0
        wait_until(lambda: page.wait_for_timeout(50) or len(loads) == 3 and any(200 < at < 1500 for at in positions),
                   60, "playing rewind", interval_s=0)
        assert toggle.get_attribute("aria-label") == "Pause" and rate.input_value() == "1.25"
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "paused again")
        selected("Subtitles off")
        assert offsets[-1] == 0
        pick("English")
        box = timeline.bounding_box()
        with page.expect_response(SESSION, timeout=30_000):
            timeline.click(position={"x": box["width"] * 29 / 60, "y": box["height"] / 2})
        wait_until(lambda: abs(position() - 29000) < 120 and len(loads) == 4 and positions, 60, "seek after rewind")
        selected("English")
        target = position()
        print(f"[ok] playing rewind to start, then paused seek to {target} ms")
        api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": None})
        with page.expect_response(SESSION, timeout=60_000) as alternate:
            track.select_option("1")
        assert alternate.value.ok, alternate.value.status
        session = alternate.value.json()
        start = session["stream_start_ms"]
        assert "remux" in session["decision_reason"] and 0 < start < target - 1000
        wait_until(lambda: abs(position() - target) < 120 and len(loads) == 5 and positions, 60, "paused remux")
        assert abs(loads[-1] + start - target) < 100 and abs(positions[-1] - loads[-1]) < 120, (loads, positions[:4])
        assert toggle.get_attribute("aria-label") == "Play" and rate.input_value() == "1.25"
        assert track.input_value() == "1" and timeline.get_attribute("aria-valuemax") == "60"
        selected("English")
        assert offsets[-1] == start
        print(f"[ok] French followed track 2 to 1, off survived rewind, English kept through remux at {start} ms")
        hz = decode(api.base + session["native_hls_url"], 440)
        print(f"[ok] remux {start} + {positions[-1]} ms, soundtrack {hz} Hz")
        for key, desired in [("ArrowLeft", target - 5000), ("ArrowRight", target)]:
            timeline.press(key)
            wait_until(lambda: abs(position() - desired) < 120 and positions and abs(start + positions[-1] - desired) < 120,
                       8, f"{key} within the remux")
        assert len(loads) == 5 and len(sessions) == 5, (loads, len(sessions))
        close_player(page, sessions, stopped, 5)

        saved = saved_remux(api, item_id, token, target, 60000)
        print(f"[ok] mpv saved {saved} ms at 1.25x; all {len(stopped)} jobs released")
        api("PUT", f"/api/v1/me/profiles/{kids['id']}", kids)
        stop_before_open = True
        with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
            page.get_by_test_id("detail-play-btn").click()
        page.get_by_role("button", name="Retry playback").wait_for(timeout=30_000)
        assert "This stream ended." in page.get_by_role("alert").inner_text()
        assert len(loads) == len(sessions) == 6 and not page.get_by_test_id("mpv-stage").count()
        page.get_by_test_id("close-player-btn").click()
        print("[ok] stopped conversion showed Retry without starting another job")
        browser.close()


def short_conversion(ctx, item_id):
    api = ctx["api"]
    offsets = []
    positions = []

    def invoke(command):
        if command["command"] == "mpv_load":
            offsets.append(command["streamStartMs"])
            positions.clear()
        result = send(command)
        positions.extend(event["position_ms"] for event in result["events"] if event["kind"] == "position")
        return result

    with native_engine(api.base) as send:
        browser, page, token, kids = desktop(ctx, invoke, capped=True)
        sessions, stopped = observe_jobs(page)
        stage = page.get_by_test_id("mpv-stage")
        toggle = page.get_by_test_id("mpv-play-toggle")
        timeline = page.get_by_test_id("mpv-seek")
        track = page.get_by_role("combobox", name="Audio track", exact=True)

        def position():
            return int(stage.get_attribute("data-position-ms", timeout=5000))

        for target in (2500, 7790):
            before = len(sessions)
            page.get_by_test_id("detail-play-btn").click()
            wait_until(lambda: position() > 250 and len(offsets) == before + 1 and positions, 60, "short conversion")
            toggle.click()
            wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "paused")
            box = timeline.bounding_box()
            timeline.click(position={"x": box["width"] * target / 8000, "y": box["height"] / 2})
            wait_until(lambda: abs(position() - target) < 100 and positions and len(offsets) == len(sessions) and
                       abs(positions[-1] + offsets[-1] - target) < 100,
                       8, "short paused seek")
            after_seek = len(sessions)
            assert after_seek - before in (1, 2), offsets
            api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": None})
            with page.expect_response(SESSION) as alternate:
                track.select_option("1")
            session = alternate.value.json()
            start = session["stream_start_ms"]
            assert "remux" in session["decision_reason"] and 0 < start < target - 300
            wait_until(lambda: track.input_value() == "1" and toggle.get_attribute("aria-label") == "Play" and
                       len(offsets) == after_seek + 1 and offsets[-1] == start and positions, 5, "paused remux")
            page.wait_for_timeout(400)
            assert page.evaluate("window.nativeEnds") == 0, (target, start, positions)
            assert abs(position() - target) < 100 and abs(start + positions[-1] - target) < 100, (target, start, positions)
            print(f"[ok] short paused remux at {start} + {positions[-1]} ms, no early EOF")
            close_player(page, sessions, stopped, after_seek + 1)
            api("PUT", f"/api/v1/me/profiles/{kids['id']}", kids)
        browser.close()


def long_movie(media):
    return movie(media, duration=300, gop=144, size="320x180")


def uncached_seek(ctx, item_id):
    api = ctx["api"]
    receiver = Api(api.base)
    target = 295330
    marker(api, item_id, "intro", 0, target)
    offsets = []
    positions = []
    durations = []
    skipped = threading.Event()

    def paced(method, path, raw):
        if path.endswith(".m4s"):
            time.sleep(0.075)
            # Keep the end of the film out of mpv's cache until the skip has opened it again.
            if int(path[-9:-4]) >= 40:
                skipped.wait(60)
        return receiver(method, path, raw=raw)

    def invoke(command):
        if command["command"] == "mpv_load":
            path = command["url"][len(api.base):]
            if len(offsets) == 2:
                skipped.set()
            if len(offsets) == 1:
                def complete():
                    manifest = receiver("GET", path, raw=True)[2]
                    return manifest if b"#EXT-X-ENDLIST" in manifest else None

                manifest = wait_until(complete, 120, "complete remux")
                assert manifest.count(b"#EXTINF") == 50
            offsets.append(command["streamStartMs"])
            command = {**command, "url": proxy + path}
            positions.clear()
            durations.clear()
            segments.clear()
        result = send(command)
        for event in result["events"]:
            if event["kind"] == "position":
                positions.append(offsets[-1] + event["position_ms"])
            if event["kind"] == "duration":
                durations.append(event["duration_ms"])
        return result

    with observe_segments(paced) as (proxy, segments), native_engine(proxy) as send:
        browser, page, token, kids = desktop(ctx, invoke, capped=True)
        api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": 200_000})
        sessions, stopped = observe_jobs(page)
        stage = page.get_by_test_id("mpv-stage")
        toggle = page.get_by_test_id("mpv-play-toggle")
        rate = page.get_by_test_id("mpv-rate-select")
        track = page.get_by_role("combobox", name="Audio track", exact=True)

        def position():
            return int(stage.get_attribute("data-position-ms", timeout=5000))

        page.get_by_test_id("detail-play-btn").click()
        wait_until(lambda: position() > 250, 60, "first conversion")
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "paused")
        rate.select_option("1.25")
        wait_until(lambda: rate.input_value() == "1.25", 5, "rate")
        paused = position()
        api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": None})
        with page.expect_response(SESSION) as alternate:
            track.select_option("1")
        assert "remux" in alternate.value.json()["decision_reason"]
        wait_until(lambda: abs(position() - paused) < 120 and len(offsets) == 2 and durations and positions,
                   60, "paused remux at the same position")
        page.wait_for_timeout(500)
        assert abs(positions[-1] - paused) < 120, (paused, positions[-4:])
        assert offsets[0] == 0 and offsets[1] <= 1 and abs(durations[-1] - 300000) < 100, (offsets, durations)
        assert segments and all(int(name[-9:-4]) < 49 for name in segments), segments[-3:]
        print(f"[mpv] paused at {position()} ms, fetched {len(segments)}/50 segments, duration {durations[-1]} ms")
        began = time.monotonic()
        page.get_by_test_id("skip-intro-btn").click(timeout=30_000)
        wait_until(lambda: abs(position() - target) < 120 and positions and abs(positions[-1] - target) < 120,
                   60, "paused near end", 0.05)
        elapsed = time.monotonic() - began
        page.wait_for_timeout(500)
        assert page.evaluate("window.nativeEnds") == 0, (positions[-6:], segments[-3:])
        assert toggle.get_attribute("aria-label") == "Play" and abs(position() - target) < 120
        assert len(offsets) == 3 and abs(positions[-1] - target) < 120, (offsets, positions[-4:])
        print(f"[ok] skipped to {positions[-1]} ms in {elapsed:.3f} s, still paused")
        toggle.click()
        # mpv's events only arrive during a call to the page.
        wait_until(lambda: page.wait_for_timeout(50) or any(target + 250 < at < target + 1500 for at in positions),
                   20, "playing near end", interval_s=0)
        print(f"[ok] played through {position()} ms, no premature EOF")
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 5, "paused again")
        rewind = position() - 30000
        page.get_by_test_id("mpv-seek").press("Shift+ArrowLeft")
        wait_until(lambda: abs(position() - rewind) < 120 and positions and abs(positions[-1] - rewind) < 120,
                   60, "paused rewind")
        page.wait_for_timeout(500)
        assert abs(positions[-1] - rewind) < 120, (rewind, positions[-4:])
        assert track.input_value() == "1" and rate.input_value() == "1.25" and toggle.get_attribute("aria-label") == "Play"
        assert page.evaluate("window.nativeEnds") == 0 and len(offsets) == 4, offsets
        assert all(session.request.post_data_json["audio_stream_index"] == 1 for session in sessions[1:])
        hz = decode(api.base + sessions[-1].json()["native_hls_url"], 440)
        close_player(page, sessions, stopped, 4)

        saved = saved_remux(api, item_id, token, rewind, 300000)
        print(f"[ok] saved rewind to {saved} ms, {hz} Hz at 1.25x, all four jobs stopped")
        browser.close()


def cleared_conversion(ctx, item_id):
    """mpv skips segments the worker no longer has and calls that the end of the film."""
    api = ctx["api"]
    receiver = Api(api.base)
    settings = "/api/v1/admin/settings/transcode"
    original = api("GET", settings)
    api("PUT", settings, {**original, "max_concurrent_transcodes": 1, "idle_timeout_minutes": 1})
    scratch = ctx["worker_log"].parent / "worker" / "transcode"
    limited = [True]
    loads = []

    def held(method, path, raw):
        # Hold back everything after the first 16 seconds, like a film longer than mpv's cache.
        if limited[0] and path.endswith(".m4s") and int(path[-9:-4]) >= 8:
            return 410, {}, b""
        return receiver(method, path, raw=raw)

    def invoke(command):
        if command["command"] == "mpv_load":
            loads.append(command["streamStartMs"])
            command = {**command, "url": proxy + command["url"][len(api.base):]}
        return send(command)

    with observe_segments(held) as (proxy, _), native_engine(proxy) as send:
        browser, page, _, kids = desktop(ctx, invoke, capped=True)
        api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": 200_000})
        sessions, _ = observe_jobs(page)
        stage = page.get_by_test_id("mpv-stage")
        toggle = page.get_by_test_id("mpv-play-toggle")

        def position():
            return int(stage.get_attribute("data-position-ms", timeout=5000) or 0)

        page.get_by_test_id("detail-play-btn").click()
        wait_until(lambda: position() > 3000, 60, "conversion playing")
        toggle.click()
        first = scratch / sessions[0].json()["session_id"]

        def converting():
            # mpv follows a playlist that is still growing, even while paused.
            texts = [path.read_bytes() for path in first.glob("*.m3u8")]
            return any(b"#EXTINF" in text and b"#EXT-X-ENDLIST" not in text for text in texts)

        wait_until(lambda: page.wait_for_timeout(200) or not converting(), 600, "conversion to finish", 1)
        wait_until(lambda: page.wait_for_timeout(200) or not first.exists(), 130, "paused conversion to expire", 1)
        assert len(loads) == 1, "a paused player reopened"
        limited[0] = False
        toggle.click()
        wait_until(lambda: page.wait_for_timeout(50) or len(loads) == 2, 60, "mpv to reopen the film")
        assert 13_000 < loads[1] < 17_000, loads
        wait_until(lambda: position() > loads[1] + 2000, 60, "film to continue")
        assert toggle.get_attribute("aria-label") == "Pause" and not page.get_by_role("alert").count()

        # A stream someone stopped stays stopped.
        limited[0] = True
        second = sessions[-1].json()["session_id"]
        track = page.get_by_role("combobox", name="Audio track", exact=True)
        track.select_option("1" if track.input_value() != "1" else "2")
        wait_until(lambda: page.wait_for_timeout(50) or len(loads) == 3, 60, "a new conversion to stop")
        third = sessions[-1].json()["session_id"]
        assert third != second
        assert api("POST", f"/api/v1/admin/dashboard/streams/{third}/stop", raw=True)[0] in (200, 204)
        page.get_by_test_id("video-player-modal").get_by_role("alert").wait_for(timeout=30_000)
        assert "stream ended" in page.get_by_test_id("video-player-modal").get_by_role("alert").inner_text()
        assert len(loads) == 3, loads
        browser.close()
        api("PUT", settings, original)
        print(f"[ok] mpv continued at {loads[1]} ms after its conversion was cleared, and stayed stopped when stopped")


def replay_conversion(ctx, item_id):
    with native_engine(ctx["base"]) as send:
        browser, page, token, _ = desktop(ctx, send, capped=True)
        sessions, stopped = observe_jobs(page)
        page.get_by_test_id("detail-play-btn").click()
        stage = page.get_by_test_id("mpv-stage")
        rate = page.get_by_test_id("mpv-rate-select")
        track = page.get_by_role("combobox", name="Audio track", exact=True)
        timeline = page.get_by_test_id("mpv-seek")
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) > 250, 60, "first conversion")
        rate.select_option("1.25")
        wait_until(lambda: rate.input_value() == "1.25", 5, "rate")
        with page.expect_response(SESSION):
            track.select_option("1")
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) > 500 and track.input_value() == "1",
                   60, "converted commentary")
        box = timeline.bounding_box()
        with page.expect_response(SESSION) as ending:
            timeline.click(position={"x": box["width"] * 58 / 60, "y": box["height"] / 2})
        assert abs(ending.value.json()["stream_start_ms"] - 58000) < 120
        replay(page, ctx["api"], item_id, token, 60000, 1)
        assert len(sessions) == 4 and sessions[-1].json()["stream_start_ms"] == 0
        assert sessions[-1].request.post_data_json["audio_stream_index"] == 1 and track.input_value() == "1"
        close_player(page, sessions, stopped, 4)
        print("[ok] one conversion slot, restarted the offset playlist at zero, all four jobs closed")
        browser.close()


if __name__ == "__main__" and on_macos("every mpv scenario", BRIDGE):
    run_movie_test(make_subtitled_movie, markers)
    run_movie_test(movie, skip_conversion, pace_hls=True)
    run_movie_test(lambda media: movie(media, duration=8, gop=24), short_conversion)
    run_movie_test(long_movie, uncached_seek)
    run_movie_test(long_movie, cleared_conversion)
    run_movie_test(make_subtitled_movie, recovery)
    run_movie_test(subtitled_movie, conversion, pace_hls=True)
    run_movie_test(movie, replay_conversion, pace_hls=True)
