"""Watch a two-track film across real short-lived MinIO links."""

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.dont_write_bytecode = True

from run_phase6_web_e2e import ADMIN_PASSWORD, S3_BUCKET, sign_in, sigv4, start_minio, status_of, wait_until
from run_phase7_audio_e2e import (
    FILM, VIDEO, add_subtitles, choose_captions, expect_captions, make_subtitled_movie, prepare, run_media_test,
)
from run_phase7_adaptive_e2e import movie
from run_phase7_mpv_e2e import ADAPTER, SESSION, native_engine, observe_jobs


def film(media):
    return add_subtitles(movie(media, duration=24, gop=24))


def mpv(ctx, item_id):
    api = ctx["api"]
    member = api("POST", "/api/v1/admin/users", {
        "username": "viewer", "display_name": "Viewer", "password": ADMIN_PASSWORD,
        "is_admin": False, "content_rating_limit": None, "max_bitrate_bps": None,
    })
    grants = f"/api/v1/admin/users/{member['id']}/permissions"
    allowed = {"permissions": [{
        "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]}
    api("PUT", grants, allowed)
    prefix = f"http://{ctx['s3_host']}/{S3_BUCKET}/media/"
    links, events, stops, starts, clock = [], [], [], [], []

    def invoke(command):
        if command["command"] == "mpv_load":
            links.append(command["url"])
            starts.append(command["startPositionMs"] or 0)
            events.clear()
            clock.clear()
        if command["command"] == "mpv_stop":
            stops.append(len(links))
        reply = send(command)
        events.extend(reply["events"])
        clock.extend((time.monotonic(), event["position_ms"]) for event in reply["events"] if event["kind"] == "position")
        return reply

    with native_engine(api.base, s3_prefix=prefix) as send:
        browser, page, token = sign_in(ctx, "mpv-renew", username=member["username"])
        page.expose_function("nativeCommand", invoke)
        page.add_init_script(ADAPTER)
        page.reload(wait_until="networkidle")
        sessions, stopped = observe_jobs(page)
        renewals = []
        page.on("response", lambda response: renewals.append(response.status) if response.url.endswith("/renew") else None)
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").click()
        stage = page.get_by_test_id("mpv-stage")
        toggle = page.get_by_test_id("mpv-play-toggle")
        rate = page.get_by_test_id("mpv-rate-select")
        audio = page.get_by_test_id("mpv-audio-select")
        subtitles = page.get_by_test_id("mpv-subtitle-select")
        scrub = page.get_by_test_id("mpv-seek")

        def position():
            return int(stage.get_attribute("data-position-ms", timeout=1000))

        def after_load(count):
            page.wait_for_timeout(40)
            return len(links) == count and clock

        def check_tracks(subtitle):
            tracks = next(event["tracks"] for event in reversed(events) if event["kind"] == "tracks")
            selected = [track for track in tracks if track["selected"]]
            assert [track["source_index"] for track in selected if track["track_type"] == "audio"] == [1]
            assert [track["sidecar_id"] for track in selected if track["track_type"] == "sub"] == subtitle
            assert not any(event["kind"] in ("error", "playback_error") for event in events)

        wait_until(lambda: position() > 250, 10, "native direct playback")
        assert sessions[0].json()["delivery"] == "s3_direct" and links[0].startswith(prefix)
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "pause")
        rate.select_option("1.5")
        audio.select_option("1")
        french = subtitles.locator("option").filter(has_text="French").get_attribute("value")
        subtitles.select_option(french)
        box = scrub.bounding_box()
        scrub.click(position={"x": box["width"] * 7.33 / 24, "y": box["height"] / 2})
        wait_until(lambda: abs(position() - 7330) < 100 and subtitles.input_value() == french and
                   audio.input_value() == "1", 3, "paused commentary and French subtitles")
        target = position()
        wait_until(lambda: after_load(2), 12, "first renewed native load", interval_s=0)
        page.wait_for_timeout(600)
        assert renewals == [200] and len(sessions) == 1 and not stops
        assert links[0] != links[1] and links[1].startswith(prefix)
        assert abs(position() - target) < 100 and toggle.get_attribute("aria-label") == "Play"
        print(f"[mpv] renewed at {position()} ms, audio={audio.input_value()}, subtitles={subtitles.input_value()}, "
              f"pause events={[event['paused'] for event in events if event['kind'] == 'paused']}")
        assert not any(event["kind"] == "paused" and not event["paused"] for event in events)
        check_tracks([next(sub["id"] for sub in sessions[0].json()["subtitles"] if sub["language"] == "fr")])
        assert audio.input_value() == "1" and rate.input_value() == "1.5"
        assert subtitles.locator("option:checked").inner_text().startswith("French")
        subtitles.select_option("off")
        toggle.click()
        wait_until(lambda: position() > target + 250, 3, "resume after renewal")
        wait_until(lambda: after_load(3), 12, "renewal during play", interval_s=0)
        assert renewals == [200, 200] and len(sessions) == 1 and len(set(links)) == 3
        assert status_of(links[0]) == 403 and links[2].startswith(prefix)
        wait_until(lambda: page.wait_for_timeout(40) or position() >= starts[2] + 300, 3,
                   "clock advancing on renewed link", interval_s=0)
        assert abs(clock[0][1] - starts[2]) < 250, (starts[2], clock)
        print(f"[mpv] playing renewal requested {starts[2]} ms, first position {clock[0][1]} ms")
        assert position() > target + 5000 and toggle.get_attribute("aria-label") == "Pause"
        before, start = clock[-1]
        page.wait_for_timeout(1400)
        after, end = clock[-1]
        assert after - before >= 1.2, clock
        speed = (end - start) / ((after - before) * 1000)
        assert 1.3 < speed < 1.7, (speed, clock)
        assert audio.input_value() == "1" and subtitles.input_value() == "off"
        check_tracks([])
        toggle.click()
        wait_until(lambda: toggle.get_attribute("aria-label") == "Play", 3, "pause before removing access")
        target = position()
        print(f"[ok] expired first URL refused, second renewal kept Off, audio 1 and {speed:.2f}x")
        api("PUT", grants, {"permissions": []})
        retry = page.get_by_role("button", name="Retry playback")
        retry.wait_for(timeout=12_000)
        assert "renew" in page.get_by_role("alert").inner_text()
        assert renewals == [200, 200, 403] and not stage.count() and stops == [3]
        api("PUT", grants, allowed)
        with page.expect_response(SESSION) as reopened:
            retry.click()
        request = reopened.value.request.post_data_json
        assert request["item_id"] == item_id and request["audio_stream_index"] == 1
        assert abs(request["start_position_ms"] - target) < 100
        wait_until(lambda: after_load(4) and abs(position() - target) < 120, 8, "paused retry")
        assert toggle.get_attribute("aria-label") == "Play" and rate.input_value() == "1.5"
        assert subtitles.input_value() == "off" and page.evaluate("window.nativeEnds") == 0
        page.get_by_test_id("close-player-btn").click()
        session = reopened.value.json()
        expected = [session["session_id"]] if session["delivery"] == "worker_hls" else []

        def closed():
            page.wait_for_timeout(40)
            progress = api("GET", f"/api/v1/items/{item_id}", token=token)["summary"].get("progress") or {}
            return (stops == [3, 4] and stopped == expected and progress.get("selected_audio_stream") == 1
                    and progress.get("playback_rate") == 1.5 and abs(progress["position_ms"] - target) < 120)

        wait_until(closed, 5, "mpv stop, conversion release and saved progress")
        assert len(sessions) == 2
        print(f"[ok] 403 stopped mpv, fresh authorization restored paused playback at {target} ms")
        browser.close()


def browser_video(ctx, item_id):
    browser, page, _ = sign_in(ctx, "renew")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    with page.expect_response(SESSION) as opened:
        page.get_by_test_id("detail-play-btn").click()
    assert opened.value.json()["delivery"] == "s3_direct" and opened.value.request.post_data_json["item_id"] == item_id
    video = page.get_by_test_id(VIDEO)
    page.wait_for_function("document.querySelector('video')?.currentTime > 0.25")
    video.evaluate("video => { video.pause(); video.currentTime = 7.33; video.playbackRate = 1.5; }")
    for language in ("fr", None):
        choose_captions(video, language)
        text = "Français: Red" if language else None
        expect_captions(video, language, text, 7, 8)
        first = video.evaluate("video => video.currentSrc")
        with page.expect_response("**/api/v1/playback/session/*/renew", timeout=12_000) as renewal:
            page.wait_for_function("old => { const video = document.querySelector('video'); "
                                   "return video.currentSrc !== old && video.readyState >= 3 && !video.seeking; }",
                                   arg=first, timeout=12_000)
        assert renewal.value.ok and ctx["s3_host"] in video.evaluate("video => video.currentSrc")
        assert video.evaluate("video => video.paused && Math.abs(video.currentTime - 7.33) < .1 && video.playbackRate === 1.5")
        expect_captions(video, language, text, 7, 8)
    browser.close()


def run(exercise, *, fixture=film, webkit=False):
    with tempfile.TemporaryDirectory(prefix="prism-p7-s3-", dir=os.environ.get("PRISM_TEST_DATA_DIR")) as tmp:
        container, port = start_minio(Path(tmp))
        try:
            host = f"127.0.0.1:{port}"
            wait_until(lambda: sigv4(host, "PUT", f"/{S3_BUCKET}") == 200, 60, "MinIO bucket")
            run_media_test(fixture, prepare, exercise, s3_host=host, webkit=webkit)
        finally:
            subprocess.run(["docker", "rm", "-f", "-v", container], check=True, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    run(mpv)
    run(browser_video, fixture=make_subtitled_movie)
    run(browser_video, webkit=True)
