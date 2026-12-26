"""Recover from a real decoder rejection after the browser recognizes an MP4."""

import sys
import time

sys.dont_write_bytecode = True

from run_phase6_web_e2e import put_progress_from
from run_phase7_audio_e2e import (
    APPLE_HLS, FILM, VIDEO, attach_meter, hear, on_macos, prepare, run_media_test, sign_in,
)
from run_phase7_native_hls_e2e import decode
from run_phase7_partial_playback_e2e import movie
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_seek_e2e import close_player, observe_jobs


def switch_audio(ctx, video, position, file_id):
    page = video.page
    video.evaluate("video => { video.playbackRate = 1.25; }")
    with page.expect_response("**/api/v1/playback/session") as alternate:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    request = alternate.value.request.post_data_json
    assert request["retry_video_decode"] and request["audio_stream_index"] == 2
    assert abs(request["start_position_ms"] - position * 1000) < 50
    job = alternate.value.json()
    assert job["media_file_id"] == file_id and "decode" in job["decision_reason"]
    url = ctx["base"] + job["native_hls_url"]
    page.wait_for_function("""([media, url]) => media.src === url && media.paused && !media.seeking &&
        media.readyState >= 2 && media.videoWidth > 0""", arg=[video.element_handle(), url], timeout=60_000)
    assert video.evaluate("video => video.playbackRate") == 1.25
    assert abs(job["stream_start_ms"] / 1000 + video.evaluate("video => video.currentTime") - position) < .12
    print(f"[ok] paused switch at {position:.3f} s kept conversion, 1.25x and track 2 ({decode(url, 880)} Hz)")


def watch(ctx, item_id, *, native=False, legacy=False):
    browser, page, _ = sign_in(ctx, "decode")
    if native:
        page.evaluate("""for (const name of ['MediaSource', 'ManagedMediaSource', 'WebKitMediaSource']) {
            Object.defineProperty(window, name, { value: undefined });
        }""")
    put_progress_from(page, item_id, 7330, 7.33 / 16, False)
    sessions, stopped = observe_jobs(page)
    renewals = []
    page.on("request", lambda request: renewals.append(True) if request.url.endswith("/renew") else None)
    if legacy:
        def ignore_retry(route):
            body = route.request.post_data_json
            body.pop("retry_video_decode", None)
            route.fulfill(response=route.fetch(post_data=body))

        page.route("**/api/v1/playback/session", ignore_retry)
    page.evaluate("""() => {
        window.decodeErrors = [];
        document.addEventListener('error', ({target}) => {
            if (target.dataset?.testid === 'prism-video-element') {
                window.decodeErrors.push([target.error?.code, target.videoWidth]);
            }
        }, true);
    }""")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    began = time.monotonic()
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    alert = page.get_by_test_id("video-player-modal").get_by_role("alert")
    if ctx["s3_host"]:
        convert = page.get_by_role("button", name="Play through worker")
        convert.or_(alert).wait_for(timeout=30_000)
        assert convert.is_visible() and len(sessions) == 1 and not renewals, (len(sessions), len(renewals))
        assert video.evaluate("video => video.paused")
        convert.press("Enter")
    page.wait_for_function("""() => {
        const video = document.querySelector('[data-testid=prism-video-element]');
        return document.querySelector('[data-testid=video-player-modal] [role=alert]') ||
            (video && !video.paused && !video.seeking && video.readyState >= 2 &&
             video.currentTime > ('nativeHls' in video.dataset ? .6 : 7.93));
    }""", timeout=60_000)
    errors = page.evaluate("window.decodeErrors")
    assert sessions[0].json()["delivery"] == ("s3_direct" if ctx["s3_host"] else "worker_stream")
    assert sessions[0].request.post_data_json["start_position_ms"] == 7330
    assert not renewals, len(renewals)
    offset = 0
    if ctx["browser"].browser_type.name == "chromium":
        assert not errors and len(sessions) == 1
        attach_meter(video)
        tone = hear(video, 440)
    else:
        assert len(sessions) == 2 and errors[0] == [3, 320], (errors, len(sessions), alert.all_text_contents())
        request = sessions[1].request.post_data_json
        assert request["media_file_id"] == sessions[0].json()["media_file_id"] and request["item_id"] == item_id
        assert request["retry_video_decode"] and request["start_position_ms"] == 7330
        if legacy:
            assert errors == [[3, 320]] * 2 and not stopped and alert.is_visible(), errors
            page.get_by_role("button", name="Retry playback").wait_for()
            browser.close()
            print("[ok] old worker returned the same file twice, no retry loop")
            return
        job = sessions[1].json()
        assert job["delivery"] == "worker_hls" and "decode" in job["decision_reason"]
        assert errors == [[3, 320]] and not alert.count(), errors
        video.evaluate("video => video.pause()")
        if video.evaluate("video => 'nativeHls' in video.dataset"):
            assert video.evaluate("video => video.src") == ctx["base"] + job["native_hls_url"]
            offset = job["stream_start_ms"] / 1000
        else:
            assert not native
        tone = decode(ctx["base"] + job["native_hls_url"], 440)
    position, pixel = video.evaluate("""video => {
        const draw = document.createElement('canvas').getContext('2d');
        draw.drawImage(video, 0, 0);
        return [video.currentTime, [...draw.getImageData(30, 30, 1, 1).data]];
    }""")
    position += offset
    assert 7.93 <= position < 7.83 + time.monotonic() - began and pixel[0] > 210 and max(pixel[1:3]) < 55, (position, pixel)
    print(f"[ok] {len(sessions)} opens, {len(renewals)} renewals, red frame at {position:.3f} s, {tone} Hz")
    if native:
        switch_audio(ctx, video, position, sessions[0].json()["media_file_id"])
    if errors:
        close_player(page, sessions[1:], stopped, 2 if native else 1)
    else:
        page.get_by_test_id("close-player-btn").click()
    assert len(sessions) == 1 + len(errors) + int(native) and not renewals
    browser.close()


def profile_one(media):
    movie(media, "vp9", "libopus", vp9_format="yuv444p")


def local(ctx, item_id):
    watch(ctx, item_id)
    watch(ctx, item_id, legacy=True)


if __name__ == "__main__":
    run_media_test(profile_one, prepare, local, webkit=True)
    if on_macos("a refused S3 film converted for WebKit", APPLE_HLS):
        run_remote(lambda ctx, item_id: watch(ctx, item_id, native=True),
                   fixture=lambda media: movie(media, "vp9", "libopus", vp9_format="yuv444p10le"), webkit=True, link_ttl=None)
    run_media_test(profile_one, prepare, watch)
