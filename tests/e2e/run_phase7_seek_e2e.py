"""Seek through a growing worker playlist with only one conversion slot."""

import sys
import time

sys.dont_write_bytecode = True

from player_ui import reveal_video_controls
from run_phase7_audio_e2e import (
    FILM, VIDEO, attach_meter, check_position, choose_captions, expect_captions, hear,
    make_subtitled_movie, run_movie_test, sign_in, take_request, wait_until,
)
from run_phase7_adaptive_e2e import DURATION, movie


def observe_jobs(page):
    sessions = []
    stopped = []

    def record(response):
        if response.url.endswith("/playback/session"):
            sessions.append(response)
        if response.request.method == "DELETE" and "/transcode/" in response.url and response.status == 204:
            stopped.append(response.url.rsplit("/", 1)[1])

    page.on("response", record)
    return sessions, stopped


def close_player(page, sessions, stopped, expected):
    reveal_video_controls(page)
    with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
        page.get_by_test_id("close-player-btn").click()
    assert [response.status for response in sessions] == [200] * expected
    assert sorted(response.json()["session_id"] for response in sessions) == sorted(stopped)


def seek(ctx, item_id):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    wait_until(lambda: api("GET", f"/api/v1/items/{item_id}").get("trickplay_vtt_artifact_id"), 120, "trickplay")
    browser, page, _ = sign_in(ctx, "seek")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    hear(video, 440)
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 0.5; }")
    check_position(video, 0.5)
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Opening", 0, 2)
    track = page.get_by_role("combobox", name="Audio track", exact=True)
    timeline = page.get_by_test_id("trickplay-scrub")
    timeline.wait_for()
    endpoint = "**/api/v1/playback/session"
    sessions, stopped = observe_jobs(page)
    requests = []
    page.on("request", lambda request: requests.append(request) if request.url.endswith("/playback/session") else None)
    with page.expect_response("**/transcode/**/index.m3u8*") as first, page.expect_response(endpoint) as initial:
        track.select_option("2")
    session = initial.value.json()
    playlist = first.value.text()
    assert "#EXTINF:" in playlist and "#EXT-X-ENDLIST" not in playlist
    assert session["stream_start_ms"] == 0 and abs(session["duration_ms"] - 24000) < 100, session["duration_ms"]
    player = f"document.querySelector('video[data-testid={VIDEO}]')"
    page.wait_for_function(f"{player}.readyState >= 2 && !{player}.seeking")
    print(f"[seek] {playlist.count('#EXTINF:')} segments, {video.evaluate('video => video.duration')} s player, "
          f"{timeline.get_attribute('aria-valuemax')} s scrubber, {session['duration_ms']} ms film")
    check_position(video, 0.5)
    expect_captions(video, "fr", "Français: Opening", 0, 2)
    assert timeline.get_attribute("aria-valuemax") == "24"
    video.evaluate("video => { video.currentTime = 1.25; }")
    check_position(video, 1.25)
    held = []
    page.route("**/api/v1/transcode/*", lambda route: held.append(route), times=1)
    box = timeline.bounding_box()
    begin = time.monotonic()
    timeline.click(position={"x": box["width"] * 7.33 / 24, "y": box["height"] / 2})
    release = take_request(page, held)
    assert release.request.method == "DELETE" and release.request.url.endswith(session["session_id"])
    page.wait_for_timeout(300)
    assert len(requests) == 1, len(requests)
    with page.expect_response(endpoint) as replacement:
        release.continue_()
    request = replacement.value.request.post_data_json
    assert request["audio_stream_index"] == 2 and request["media_file_id"] == session["media_file_id"]
    assert abs(request["start_position_ms"] - 7330) < 100 and replacement.value.ok
    landed = check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    choose_captions(video, None)
    print(f"[ok] paused far seek decoded the red frame at {landed:.3f} s in {time.monotonic() - begin:.2f} s")

    page.route(endpoint, lambda route: held.append(route), times=1)
    timeline.press("ArrowRight")
    pending = take_request(page, held)
    assert abs(pending.request.post_data_json["start_position_ms"] - 12330) < 100
    late = pending.fetch()
    assert late.ok, late.status
    timeline.press("ArrowRight")
    timeline.press("ArrowRight")
    with page.expect_response(lambda response: response.url.endswith("/playback/session") and
                              response.request.post_data_json["start_position_ms"] > 21000) as latest:
        pending.fulfill(response=late)
    assert latest.value.ok and latest.value.request.post_data_json["audio_stream_index"] == 2
    check_position(video, 22.33)
    expect_captions(video, None, None)
    wait_until(lambda: page.wait_for_timeout(20) or late.json()["session_id"] in stopped, 20, "late job released", interval_s=0)
    assert track.input_value() == "2"
    print("[ok] rapid keyboard seeks passed a late response, reached 22.33 s, track 2 paused at 1.25x")
    with page.expect_response(endpoint) as rewind:
        timeline.press("Home")
    assert not rewind.value.request.post_data_json["start_position_ms"] and rewind.value.ok
    check_position(video, 0)
    expect_captions(video, None, None)
    video.evaluate("video => video.play()")
    hear(video, 880)
    with page.expect_response(endpoint) as far:
        video.evaluate("video => { video.currentTime = 20.5; }")
    assert far.value.ok and far.value.request.post_data_json["start_position_ms"] == 20500
    page.wait_for_function(f"{player}.currentTime > 20.5 && !{player}.paused && {player}.readyState >= 2")
    heard = hear(video, 880)
    assert video.evaluate("video => video.playbackRate") == 1.25
    page.wait_for_function(f"{player}.ended", timeout=30_000)
    duration = video.evaluate("video => video.duration")
    assert abs(duration - 24) < 0.2
    close_player(page, sessions, stopped, 6)
    assert len(requests) == 6

    def completed():
        progress = api("GET", f"/api/v1/items/{item_id}")["summary"].get("progress") or {}
        return progress if progress.get("completed") else None

    progress = wait_until(completed, 8, "saved completion")
    assert progress["selected_audio_stream"] == 2 and progress["percent_complete"] > 0.99, progress
    assert abs(progress["position_ms"] - 24000) < 200 and progress["playback_rate"] == 1.25, progress
    print(f"[ok] playing seek kept {heard} Hz through end {duration:.3f} s; all {len(stopped)} jobs stopped")
    browser.close()


def seek_adaptive(ctx, item_id):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": 2_000_000, "pin": None,
    })
    browser, page, token = sign_in(ctx, "seek-adaptive")
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None}, token=token)
    page.reload(wait_until="networkidle")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    sessions, stopped = observe_jobs(page)
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    hear(video, 880)
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; }")
    timeline = page.get_by_test_id("trickplay-scrub")
    assert timeline.get_attribute("aria-valuemax") == str(DURATION)
    initial = sessions[-1]
    assert "adaptive" in initial.json()["decision_reason"]
    attempts = len(sessions)
    player = f"document.querySelector('video[data-testid={VIDEO}]')"
    for target in (40.5, DURATION):
        with page.expect_response("**/api/v1/playback/session") as replacement:
            if target == DURATION:
                timeline.press("End")
            else:
                video.evaluate("(video, target) => { video.currentTime = target; }", target)
        assert replacement.value.ok, replacement.value.status
        assert replacement.value.request.post_data_json["capabilities"] == initial.request.post_data_json["capabilities"]
        assert "adaptive" in replacement.value.json()["decision_reason"]
        page.wait_for_function(f"{player}.readyState >= 2 && !{player}.seeking && {player}.videoWidth > 0", timeout=60_000)
        state = video.evaluate("video => [video.paused, video.currentTime, video.duration, video.playbackRate]")
        print(f"[seek] adaptive target {target} s: {state}")
        assert state[0] and abs(state[1] - target) < 0.12 and abs(state[2] - DURATION) < 0.2 and state[3] == 1.25
    assert attempts <= 2
    close_player(page, sessions, stopped, attempts + 2)
    print(f"[ok] adaptive seeks, {attempts - 1} format retries, {len(stopped)} jobs stopped")
    browser.close()


if __name__ == "__main__":
    run_movie_test(make_subtitled_movie, seek, pace_hls=True)
    run_movie_test(movie, seek_adaptive, pace_hls=True)
