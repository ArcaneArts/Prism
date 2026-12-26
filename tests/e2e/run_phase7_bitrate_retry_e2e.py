"""Recover when a copied video peaks above the profile limit despite a low file average."""

import json
import subprocess
import sys

sys.dont_write_bytecode = True

from run_phase7_audio_e2e import (
    Api, FILM, VIDEO, add_subtitles, attach_meter, check_position, choose_captions, expect_captions,
    hear, run_movie_test, sign_in, wait_until,
)
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_seek_e2e import close_player, observe_jobs


LIMIT = 500_000
SESSION = "/api/v1/playback/session"
DASHBOARD = "/api/v1/admin/dashboard/now-playing"


def variable_movie(media, *, native=False):
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    path = folder / f"{folder.name}.{'mp4' if native else 'webm'}"
    codecs = (["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-c:a", "aac"] if native else
              ["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-b:v", "0", "-crf", "31", "-c:a", "libopus"])
    burst = "6,9.99" if native else "12,15.99"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        f"testsrc2=size=640x360:rate=24:duration=24,drawbox=w=iw:h=ih:color=black:t=fill:enable='not(between(t,{burst}))',"
        "drawbox=w=80:h=80:color=red:t=fill:enable='between(t,7,8)'",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=24",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000:duration=24",
        "-map", "0:v", "-map", "1:a", "-map", "2:a", *codecs, "-g", "48", "-b:a", "48k",
        "-disposition:a:0", "default", "-disposition:a:1", "0", str(path),
    ], check=True)
    average = round(path.stat().st_size * 8 / 24)
    assert average < LIMIT, average
    print(f"[fixture] {average} bps average, {LIMIT} bps limit")
    return add_subtitles(path)


def finished(api, job):
    def manifest():
        status, _, body = api("GET", job["stream_url"], raw=True)
        assert status == 200, status
        return body.decode().splitlines() if b"#EXT-X-ENDLIST" in body else None

    return wait_until(manifest, 120, "finished HLS")


def segments(lines):
    for duration, name in zip(lines, lines[1:]):
        if duration.startswith("#EXTINF:"):
            yield float(duration.split(":")[1].split(",")[0]), name


def verify_rates(api, job):
    rates = []
    prefix = job["stream_url"].rsplit("/", 1)[0]
    status, _, init = api("GET", f"{prefix}/init.mp4", raw=True)
    assert status == 200, status
    stream = bytearray(init)
    for seconds, name in segments(finished(api, job)):
        status, _, body = api("GET", f"{prefix}/{name}", raw=True)
        assert status == 200, (name, status)
        rates.append(len(body) * 8 / seconds)
        stream.extend(body)
    assert len(rates) >= 8 and max(rates) <= LIMIT, rates
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", "pipe:0", "-map", "0:v:0", "-map", "0:a:0",
        "-f", "null", "-",
    ], input=stream, check=True)
    print(f"[ok] decoded {len(rates)} replacement fragments, peak {max(rates):.0f} bps")


def check_copy(ctx, viewer, item_id):
    request = {"item_id": item_id, "audio_stream_index": 2, "start_position_ms": 7330, "capabilities": {
        "containers": ["webm"], "video_codecs": ["vp9"], "audio_codecs": ["aac"],
        "max_bitrate_bps": 900_000, "supports_s3_direct_decrypt": False,
    }}
    job = viewer("POST", SESSION, request)
    assert "copying video" in job["decision_reason"], job["decision_reason"]
    directory = ctx["worker_log"].parent / "worker" / "transcode" / job["session_id"]
    prefix = job["stream_url"].rsplit("/", 1)[0]
    for seconds, name in segments(finished(viewer, job)):
        rate = (directory / name).stat().st_size * 8 / seconds
        status, _, body = viewer("GET", f"{prefix}/{name}", raw=True)
        if rate <= LIMIT:
            assert status == 200, status
            continue
        rows = ctx["api"]("GET", DASHBOARD)
        print(f"[refused] {rate:.0f} bps, HTTP {status}, job present: {directory.exists()}, Admin: {rows[0]['state']}")
        assert status == 500 and not directory.exists()
        error = json.loads(body)
        assert error["code"] == "transcode_copy_over_limit" and str(LIMIT) in error["message"]
        assert rows[0]["state"] == "failed" and rows[0]["transcode_failure"] == error["message"]
        assert not rows[0].get("transcode_session_id")
        for link in (job["stream_url"], job["native_hls_url"]):
            denied, _, payload = viewer("GET", link, raw=True)
            assert denied == 404 and json.loads(payload) == error
        denied, _, payload = ctx["api"]("GET", job["stream_url"], raw=True)
        assert denied == 403 and error["message"].encode() not in payload
        break
    else:
        raise AssertionError("The copied video never exceeded the cap")
    replacement = viewer("POST", SESSION, {**request, "retry_capped_video": True})
    assert "500 kbps" in replacement["decision_reason"], replacement["decision_reason"]
    verify_rates(viewer, replacement)
    viewer("DELETE", f"/api/v1/transcode/{replacement['session_id']}")


def repeated_copy(page, video):
    requests = []

    def ignore_retry(route):
        body = route.request.post_data_json
        requests.append(body)
        response = route.fetch(post_data={**body, "retry_capped_video": False})
        assert response.ok and "remux" in response.json()["decision_reason"]
        route.fulfill(response=response)

    page.route("**" + SESSION, ignore_retry, times=2)
    track = page.get_by_role("combobox", name="Audio track", exact=True)
    track.select_option("2")
    retry = page.get_by_role("button", name="Retry playback")
    retry.wait_for(timeout=30_000)
    assert str(LIMIT) in page.get_by_role("alert").inner_text()
    assert [body.get("retry_capped_video", False) for body in requests] == [False, True]
    with page.expect_response("**" + SESSION) as manual:
        retry.press("Enter")
    assert manual.value.request.post_data_json == requests[1]
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    with page.expect_response("**" + SESSION) as original:
        track.select_option("1")
    assert not original.value.request.post_data_json.get("retry_capped_video")
    assert original.value.request.post_data_json["capabilities"]["supports_s3_direct_decrypt"]
    assert original.value.json()["delivery"] == "worker_stream"
    check_position(video)
    print("[ok] second copy failure stopped; manual retry encoded, changing tracks restored direct play")


def watch(ctx, item_id):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": LIMIT, "pin": None,
    })
    browser, page, token = sign_in(ctx, "bitrate")
    viewer = Api(ctx["base"], token)
    viewer("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None})
    check_copy(ctx, viewer, item_id)
    page.reload(wait_until="networkidle")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    video = page.get_by_test_id(VIDEO)
    if ctx["s3_host"]:
        def allow_pixel_and_audio_measurement(route):
            video.evaluate("video => { video.crossOrigin = 'anonymous'; }")
            route.continue_()

        page.route("**" + SESSION, allow_pixel_and_audio_measurement, times=1)
    with page.expect_response("**" + SESSION) as direct:
        page.get_by_test_id("detail-play-btn").click()
    assert direct.value.json()["delivery"] == ("s3_direct" if ctx["s3_host"] else "worker_stream")
    video.wait_for()
    attach_meter(video)
    hear(video, 440)
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 7.33; }")
    check_position(video)
    choose_captions(video, "fr")
    if not ctx["s3_host"]:
        repeated_copy(page, video)
    sessions, stopped = observe_jobs(page)
    with page.expect_response(lambda response: response.url.endswith(SESSION) and
                              response.request.post_data_json.get("retry_capped_video"), timeout=60_000) as retry:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    assert len(sessions) == 2 and "remux" in sessions[0].json()["decision_reason"]
    request = retry.value.request.post_data_json
    assert request["media_file_id"] == direct.value.json()["media_file_id"] and request["audio_stream_index"] == 2
    assert abs(request["start_position_ms"] - 7330) < 120
    job = retry.value.json()
    print(f"[retry] {request['start_position_ms']} ms: {job['decision_reason']}")
    assert "500 kbps" in job["decision_reason"] and "VP9" in job["decision_reason"]
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    verify_rates(viewer, job)
    rows = api("GET", DASHBOARD)
    assert len(rows) == 1 and rows[0]["transcode_session_id"] == job["session_id"]
    assert rows[0]["transcode_mode"] == "video" and rows[0]["decision_reason"] == job["decision_reason"]
    if not video.evaluate("video => typeof video.tone === 'function'"):
        attach_meter(video)
    video.evaluate("video => video.play()")
    hear(video, 880)
    page.wait_for_function("video => video.currentTime > 16 && video.videoWidth > 0 && !video.error",
                           arg=video.element_handle(), timeout=60_000)
    tone = hear(video, 880)
    close_player(page, sessions, stopped, 2)
    print(f"[ok] played past the burst at 1.25x with {tone} Hz and no extra session")
    browser.close()


if __name__ == "__main__":
    run_movie_test(variable_movie, watch)
    run_remote(watch, fixture=variable_movie, link_ttl=None)
