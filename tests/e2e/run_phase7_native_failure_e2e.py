"""Recover the worker's conversion error when the native media element hides the HTTP response."""

import sys
from threading import Event
from urllib.parse import urljoin, urlsplit

sys.dont_write_bytecode = True

from run_phase6_web_e2e import go
from run_phase7_audio_e2e import (
    APPLE_HLS, Api, FILM, VIDEO, check_position, choose_captions, expect_captions, on_macos, prepare, run_media_test,
    wait_until,
)
from run_phase7_bitrate_retry_e2e import DASHBOARD, LIMIT, SESSION, finished, segments, variable_movie, verify_rates
from run_phase7_listen_e2e import SONGS, library, tracks
from run_phase7_native_hls_e2e import decode, observe_segments, setup
from run_phase7_seek_e2e import close_player, observe_jobs


def diagnostics(page):
    requests = []

    def observe(request):
        if request.resource_type == "xhr" and "/native/" in request.url:
            assert "authorization" not in request.headers and "?" not in request.url
            requests.append(request)

    page.on("request", observe)
    return requests


def first_segment(ctx, viewer, job):
    seconds, name = next(segments(finished(viewer, job)))
    path = ctx["worker_log"].parent / "worker" / "transcode" / job["session_id"] / name
    return path, round(path.stat().st_size * 8 / seconds)


def growing_watch(ctx, item_id, count=6):
    # With six segments WebKit can open at the live edge. With three it
    # can report playing while the clock stays on the first frame.
    receiver = Api(ctx["base"])
    release = Event()

    def partial(method, path, **kwargs):
        status, headers, body = receiver(method, path, **kwargs)
        if path.endswith("index.m3u8") and status == 200 and not release.is_set():
            body = b"#EXTINF:".join(body.split(b"#EXTINF:")[:count + 1])
        return status, headers, body

    with observe_segments(partial) as (proxy, fragments):
        watch(ctx, item_id, proxy=proxy, release=release, fragments=fragments)


def watch(ctx, item_id, *, proxy=None, release=None, fragments=None):
    api = ctx["api"]
    browser, page, token, kids = setup(ctx)
    api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": LIMIT})
    viewer = Api(ctx["base"], token)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    with page.expect_response("**" + SESSION) as direct:
        page.get_by_test_id("detail-play-btn").click()
    assert direct.value.json()["delivery"] == "worker_stream"
    video = page.get_by_test_id(VIDEO)
    wait_until(lambda: video.evaluate("media => media.readyState >= 2 && media.currentTime > 0.2"), 60, "direct video")
    # WebKit can report the new clock while the previous black frame is
    # still on screen. Require presentation of the target frame before sampling it.
    video.evaluate("""video => {
        video.pause();
        video.playbackRate = 1.25;
        const presented = (_, frame) => {
            video.frameTime = frame.mediaTime;
            if (frame.mediaTime < 7) video.requestVideoFrameCallback(presented);
        };
        video.requestVideoFrameCallback(presented);
        video.currentTime = 7.33;
    }""")
    page.wait_for_function("v => v.frameTime >= 7", arg=video.element_handle(), timeout=60_000)
    frame_time = video.evaluate("v => v.frameTime")
    assert abs(frame_time - 7.33) < 0.12, frame_time
    check_position(video)
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Red", 7, 8)
    video.evaluate("""media => {
        media.addEventListener("loadstart", () => { media.startup = null; });
        media.addEventListener("canplay", () => {
            media.startup ??= { position: media.currentTime, growing: !Number.isFinite(media.duration),
                firstBuffered: media.buffered.length ? media.buffered.start(0) : null, seeks: [] };
        });
        media.addEventListener("seeking", () => media.startup?.seeks.push(media.currentTime));
    }""")
    sessions, stopped = observe_jobs(page)
    requests = diagnostics(page)

    def measure(route):
        response = route.fetch()
        job = response.json()
        if route.request.post_data_json.get("retry_capped_video"):
            finished(viewer, job)
            job["native_hls_url"] = proxy + job["native_hls_url"]
            return route.fulfill(response=response, json=job)
        _, peak = first_segment(ctx, viewer, job)
        print(f"[copy] first fragment {peak} bps")
        assert peak > LIMIT and not requests
        route.fulfill(response=response)

    page.route("**" + SESSION, measure, times=2 if proxy else 1)
    track = page.get_by_role("combobox", name="Audio track", exact=True)
    with page.expect_response("**" + SESSION, timeout=120_000) as first:
        track.select_option("2")
    copy = first.value.json()
    print(f"[copy] {copy['stream_start_ms']} ms: {copy['decision_reason']}")
    assert "remux" in copy["decision_reason"]
    alert = page.get_by_role("alert")
    wait_until(lambda: alert.count() or len(sessions) > 1, 120, "native error or replacement")
    if alert.count():
        print(f"[failed] Watch: {alert.first.inner_text()}, worker: {api('GET', DASHBOARD)[0].get('transcode_failure')}")
    assert len(sessions) == 2 and not alert.count()
    request = sessions[-1].request.post_data_json
    assert request["item_id"] == item_id and request["media_file_id"] == copy["media_file_id"]
    assert request["retry_capped_video"] and request["audio_stream_index"] == 2
    assert abs(request["start_position_ms"] - 7330) < 120
    job = sessions[-1].json()
    print(f"[retry] {request['start_position_ms']} ms: {job['decision_reason']}")
    assert "500 kbps" in job["decision_reason"] and job["stream_start_ms"] == request["start_position_ms"]
    url = urljoin(ctx["base"], job["native_hls_url"])
    wait_until(lambda: video.evaluate("""(media, url) => media.src === url && media.readyState >= 2 &&
        media.videoWidth > 0 && !media.seeking""", url), 60, "native converted frame")
    paused, rate, seconds, width = video.evaluate("media => [media.paused, media.playbackRate, media.currentTime, media.videoWidth]")
    assert paused and rate == 1.25 and seconds < 0.12 and width == 640, (paused, rate, seconds, width)
    expect_captions(video, "fr", "Français: Red", 0, 8 - job["stream_start_ms"] / 1000)
    verify_rates(viewer, job)
    tone = decode(ctx["base"] + urlsplit(url).path, 880)
    startup, paused, seconds = video.evaluate("media => [media.startup, media.paused, media.currentTime]")
    print(f"[ready] {startup}, paused={paused} at {seconds:.3f} s")
    assert paused and seconds < 0.12
    if proxy:
        print(f"[partial] requested {fragments}")
        assert startup["growing"] and fragments[:1] == ["seg_00000.m4s"], (startup, fragments)
        release.set()
    else:
        red, green, blue = video.evaluate("""video => {
            const draw = document.createElement("canvas").getContext("2d");
            draw.drawImage(video, 0, 0);
            return Array.from(draw.getImageData(65, 50, 1, 1).data.slice(0, 3));
        }""")
        assert red > 210 and green < 45 and blue < 45, (red, green, blue)
    if startup["position"] < 0.0005:
        assert not startup["seeks"], startup
    video.evaluate("""media => {
        media.events = [];
        for (const event of ['play', 'playing', 'pause', 'waiting', 'error', 'ended', 'seeking', 'seeked']) {
            media.addEventListener(event, () => media.events.push([event, media.currentTime]));
        }
        return media.play();
    }""")

    def resumed():
        state = video.evaluate("""media => [media.error?.code, media.currentTime, media.videoWidth, media.paused,
            media.playbackRate, media.readyState, media.duration, media.events]""")
        assert not state[0] and state[1] > 3 and state[2] > 0, state
        return state

    playing = wait_until(resumed, 60, "native playback past the burst")
    print(f"[playing] {playing}")
    assert not playing[3] and playing[4] == 1.25
    first_play = next(at for event, at in playing[7] if event == "play")
    assert first_play < 0.12, playing
    if proxy:
        seeks = [at for event, at in playing[7] if event == "seeking"]
        assert len(seeks) <= 1 and all(at < 0.12 for at in seeks), playing
        wait_until(lambda: video.evaluate("media => Number.isFinite(media.duration)"), 60, "completed playlist")
    assert len(requests) == 1 and requests[0].url == ctx["base"] + copy["native_hls_url"]
    close_player(page, sessions, stopped, 2)
    print(f"[ok] native Watch resumed with {width} px picture at 1.25x, FFmpeg decoded {tone} Hz")
    browser.close()


def listen(ctx, prepared):
    api = ctx["api"]
    browser, page, token, kids = setup(ctx)
    api("PUT", f"/api/v1/me/profiles/{kids['id']}", {**kids, "max_bitrate_bps": 128_000})
    viewer = Api(ctx["base"], token)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    sessions, stopped = observe_jobs(page)
    requests = diagnostics(page)

    def damage(route):
        response = route.fetch()
        path, rate = first_segment(ctx, viewer, response.json())
        assert rate < 128_000
        with path.open("r+b") as fragment:
            fragment.truncate(path.stat().st_size - 1)
        route.fulfill(response=response)

    page.route("**" + SESSION, damage, times=1)
    page.get_by_test_id(f"track-row-{SONGS[0][0]}").get_by_role("button", name="Add to queue").click()
    subtitle = page.get_by_test_id("mini-player-subtitle")
    subtitle.filter(has_text="transcode disk").wait_for(timeout=60_000)
    rows = api("GET", DASHBOARD)
    assert len(rows) == 1 and rows[0]["state"] == "failed"
    assert subtitle.inner_text() == rows[0]["transcode_failure"] + " Press Play to retry."
    assert len(requests) == len(sessions) == 1 and requests[0].url == ctx["base"] + sessions[0].json()["native_hls_url"]
    audio = page.get_by_test_id("prism-audio-element")
    assert audio.evaluate("media => media.paused && !media.hasAttribute('src')")
    with page.expect_response("**" + SESSION) as retry:
        page.get_by_test_id("mini-player-toggle").click()
    assert retry.value.request.post_data_json["item_id"] == prepared[0][0]
    wait_until(lambda: audio.evaluate("media => !media.error && media.currentTime > 0.3"), 60, "audio retry")
    assert len(requests) == 1 and len(sessions) == 2
    tone = decode(ctx["base"] + retry.value.json()["native_hls_url"], 440)
    print(f"[ok] native Listen explained the damaged fragment, Play restored {tone} Hz")

    pending = []

    def hold_diagnostic(route):
        if route.request.resource_type == "xhr":
            pending.append(route)
        else:
            route.continue_()

    page.route("**/transcode/*/native/*/index.m3u8", hold_diagnostic)
    page.route("**" + SESSION, damage, times=2)
    with page.expect_request(lambda request: request.resource_type == "xhr" and "/native/" in request.url,
                             timeout=60_000):
        page.get_by_test_id("mini-player-scrub").press("End")
    subtitle.filter(has_text="Reconnecting…").wait_for(timeout=10_000)
    subtitle.filter(has_text="Press Play to retry.").wait_for(timeout=90_000)
    assert subtitle.inner_text() == "The connection to the stream was lost. Press Play to retry.", subtitle.inner_text()
    assert len(pending) > 5 and len(requests) - len(pending) == 1 and len(sessions) == 3, (len(pending), len(requests), len(sessions))
    for request in pending:
        request.abort()
    pending.clear()
    print("[ok] A worker that did not answer for a minute returned to manual retry")
    with page.expect_request(lambda request: request.resource_type == "xhr" and "/native/" in request.url,
                             timeout=60_000) as held:
        page.get_by_test_id("mini-player-toggle").click()
    with page.expect_event("requestfailed", predicate=lambda request: request == held.value, timeout=2000), \
            page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
        page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
    for request in pending:
        request.abort()
    assert len(sessions) == 4 and sorted(response.json()["session_id"] for response in sessions) == sorted(stopped)
    print("[ok] Stop cancelled the error lookup and released the fourth conversion")
    browser.close()


if __name__ == "__main__" and on_macos("explaining a failed conversion in WebKit", APPLE_HLS):
    run_media_test(lambda media: variable_movie(media, native=True), prepare, watch, webkit=True)
    run_media_test(lambda media: variable_movie(media, native=True), prepare, growing_watch, webkit=True)
    run_media_test(lambda media: variable_movie(media, native=True), prepare,
                   lambda ctx, item: growing_watch(ctx, item, count=3), webkit=True)
    run_media_test(library, tracks, listen, webkit=True)
