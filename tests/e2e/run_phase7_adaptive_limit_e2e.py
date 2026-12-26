"""Exercise a refused adaptive fragment, then a time range with no usable quality."""

import json
import struct
import sys
import time
from urllib.parse import urlsplit

sys.dont_write_bytecode = True

from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, FILM, VIDEO, attach_meter, hear, run_movie_test, sign_in, take_request, wait_until
from run_phase7_bitrate_retry_e2e import DASHBOARD, SESSION
from run_phase7_seek_e2e import close_player, observe_jobs


LIMIT = 2_000_000


def pad(directory, name):
    path = directory / name
    playlist = directory / f"{name.split('_')[1]}.m3u8"
    wait_until(lambda: name in playlist.read_text().splitlines(), 60, name)
    with path.open("ab") as fragment:
        fragment.write(struct.pack(">I4s", 600_008, b"free") + bytes(600_000))
    print(f"[fixture] {name}: {path.stat().st_size} bytes in 2 s")


def adaptive_limit(ctx, item_id):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": LIMIT, "pin": None,
    })
    browser, page, token = sign_in(ctx, "adaptive-limit")
    viewer = Api(ctx["base"], token)
    viewer("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None})
    page.reload(wait_until="networkidle")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    sessions, stopped = observe_jobs(page)
    fragments = []
    held = []

    def observe(response):
        name = urlsplit(response.url).path.rsplit("/", 1)[1]
        if name.endswith(".m4s"):
            fragments.append((name, response.status, time.monotonic()))
            print(f"[fetch] {name} {response.status} at {fragments[-1][2] - fragments[0][2]:.2f} s")

    page.on("response", observe)
    page.route("**/transcode/**/seg_main_00002.m4s", lambda route: held.append(route), times=1)
    page.route("**/transcode/**/seg_*_00007.m4s", lambda route: held.append(route), times=1)
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    hear(video, 880)
    # Editing the fixture must not use up the playback buffer.
    video.evaluate("video => video.pause()")
    first = take_request(page, held)
    job = sessions[-1].json()
    assert "adaptive" in job["decision_reason"] and job["session_id"] in first.request.url
    directory = ctx["worker_log"].parent / "worker" / "transcode" / job["session_id"]
    pad(directory, "seg_main_00002.m4s")
    video.evaluate("""video => {
        video.stalls = [];
        video.addEventListener('waiting', () => video.stalls.push(video.currentTime));
    }""")
    video.evaluate("video => video.play()")
    first.continue_()
    page.wait_for_function("video => video.currentTime > 4.2 && video.videoWidth === 480",
                           arg=video.element_handle(), timeout=30_000)
    assert hear(video, 880)
    requests = [(name, status) for name, status, _ in fragments if name.endswith("_00002.m4s")]
    assert requests == [("seg_main_00002.m4s", 409), ("seg_low_00002.m4s", 200)], requests
    assert video.evaluate("video => video.stalls") == []
    rows = api("GET", DASHBOARD)
    assert len(rows) == 1 and rows[0]["transcode_session_id"] == job["session_id"] and not rows[0].get("transcode_failure")
    second = take_request(page, held)
    for name in ("seg_main_00007.m4s", "seg_low_00007.m4s"):
        pad(directory, name)
    before = len(sessions)
    video.evaluate("video => {video.pause(); video.playbackRate = 1.25;}")
    position = video.evaluate("video => video.currentTime")
    with page.expect_response(second.request.url) as refused:
        second.continue_()
    assert refused.value.status == 500 and not directory.exists()
    retry = page.get_by_role("button", name="Retry playback")
    retry.wait_for(timeout=30_000)
    alert = page.get_by_role("alert").inner_text()
    failure = {"code": "transcode_encode_over_limit", "message": alert}
    assert refused.value.json() == failure
    rows = api("GET", DASHBOARD)
    assert len(sessions) == before and f"Both video qualities exceed the {LIMIT} bps limit" in alert and len(rows) == 1
    assert [status for name, status, _ in fragments if name.endswith("_00007.m4s")] == [500]
    assert rows[0]["state"] == "failed" and rows[0]["transcode_failure"] == alert
    for link in (job["stream_url"], job["native_hls_url"]):
        status, _, body = viewer("GET", link, raw=True)
        assert status == 404 and json.loads(body) == failure
    denied, _, body = api("GET", job["stream_url"], raw=True)
    assert denied == 403 and alert.encode() not in body
    print(f"[ok] no usable quality: {alert}, stopped at {position:.3f} s")
    with page.expect_response("**" + SESSION) as replacement:
        retry.press("Enter")
    request = replacement.value.request.post_data_json
    assert request["item_id"] == item_id and abs(request["start_position_ms"] - position * 1000) < 120
    assert not request.get("retry_capped_video")
    page.wait_for_function("video => video.readyState >= 2 && !video.seeking", arg=video.element_handle())
    paused, rate, resumed = video.evaluate("video => [video.paused, video.playbackRate, video.currentTime]")
    assert paused and rate == 1.25 and abs(resumed - position) < 0.12, (paused, rate, resumed)
    if not video.evaluate("video => typeof video.tone === 'function'"):
        attach_meter(video)
    video.evaluate("video => video.play()")
    page.wait_for_function("video => video.currentTime > 16 && !video.error", arg=video.element_handle(), timeout=60_000)
    tone = hear(video, 880)
    close_player(page, sessions, stopped, before + 1)
    print(f"[ok] retry at {resumed:.3f} s, 1.25x, {tone} Hz past 16 s, {len(stopped)} jobs stopped")
    browser.close()


if __name__ == "__main__":
    run_movie_test(lambda media: movie(media, duration=20), adaptive_limit)
