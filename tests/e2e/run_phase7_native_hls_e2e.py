"""Play worker HLS without a bearer header on a native WebKit media element."""

import os
import subprocess
import sys
from array import array
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from run_phase6_web_e2e import go, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import (
    Api, FILM, VIDEO, add_subtitles, choose_captions, expect_captions, prepare, run_media_test, sign_in,
)
from run_phase7_listen_e2e import SESSION, SONGS, library, tracks
from run_phase7_seek_e2e import close_player, observe_jobs


def media(folder):
    add_subtitles(movie(folder))
    library(folder)


def items(api):
    return prepare(api), tracks(api)[0][0]


def decode(url, frequency):
    result = subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", url, "-ss", "0.2", "-t", "1",
        "-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "s16le", "-",
    ], capture_output=True, timeout=30)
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
            for variant in ["main", "low"]:
                decode(urljoin(url, variant + ".m3u8"), frequency)
        hz = decode(url, frequency)
        print(f"[ok] FFmpeg decoded {hz} Hz from {session['decision_reason']} without account headers")
        page.wait_for_function("""id => {
            const player = document.querySelector(`[data-testid='${id}']`);
            return player.error || player.currentTime > 0.3;
        }""", arg=test_id, timeout=20_000)
        state = element.evaluate("media => [media.error?.code, media.readyState, media.currentTime, media.videoWidth]")
        assert not state[0] and state[1] >= 2 and state[2] > 0.3, state
        if item == film:
            assert state[3] > 0, state
        print(f"[ok] native WebKit {test_id}: {state}")
        with page.expect_response(f"**/transcode/{session['session_id']}") as stopped:
            if item == film:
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

        manifest = wait_until(growing, 25, "six segments", 0.1)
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
        with page.expect_response(SESSION, timeout=10_000) as replacement:
            timeline.press(key)
        response = replacement.value
        assert response.ok, response.status
        request = response.request.post_data_json
        session = response.json()
        assert session["delivery"] == "worker_hls"
        assert request["item_id"] == (film if element == video else song)
        requested = request["start_position_ms"] or 0
        assert abs(requested - target * 1000) < 100, (requested, target)
        start = session["stream_start_ms"] / 1000
        url = api.base + session["native_hls_url"]

        def ready():
            current = state(element)
            assert not current[5], current
            if element.evaluate("(media, url) => media.src === url", url) and current[3] >= 2 and not current[4]:
                if paused:
                    assert abs(start + current[0] - target) < 0.15, (start, current)
                    return current
                if current[0] > 0.25:
                    return current

        current = wait_until(ready, 12, f"native {key} seek", 0.05)
        absolute = start + current[0]
        assert current[1] == paused and abs(absolute - target) < (0.15 if paused else 1.5), (start, current)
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
    wait_until(lambda: video.evaluate("media => !media.paused && media.readyState >= 2 && media.currentTime > 0.25"),
               25, "native video start", 0.05)
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; }")
    first = state(video)
    assert delayed_start and supplied_without_previews, (delayed_start, supplied_without_previews)
    assert first[0] < 1.5 and first[6] > 0, first
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Opening", 0, 2)
    print(f"[ok] six segments available at startup, playing at {first[0]:.3f} s")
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
    with page.expect_response(SESSION, timeout=20_000) as alternate:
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
    wait_until(lambda: state(audio)[0] > 0.25, 15, "native audio start", 0.05)
    toggle = page.get_by_test_id("mini-player-toggle")
    toggle.click()
    wait_until(lambda: state(audio)[1], 5, "paused audio")
    scrub = page.get_by_test_id("mini-player-scrub")
    assert scrub.get_attribute("aria-valuemax") == "24"
    jump(audio, scrub, "End", 24, True)
    jump(audio, scrub, "ArrowLeft", 19, True)
    toggle.click()
    wait_until(lambda: int(scrub.get_attribute("aria-valuenow")) >= 20, 5, "advancing song position")
    assert 0.3 < state(audio)[0] < 2
    jump(audio, scrub, "Home", 0, False)
    with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
        page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
    assert len(sessions) == 10 and sorted(response.json()["session_id"] for response in sessions) == sorted(stopped)
    print(f"[ok] all {len(stopped)} native conversions closed with one slot")
    browser.close()


if __name__ == "__main__":
    os.environ["RUST_LOG"] = "prism_worker_lib=debug,tower_http=debug"
    run_media_test(media, items, native, webkit=True)
    run_media_test(media, items, timing, webkit=True, pace_hls=True)
