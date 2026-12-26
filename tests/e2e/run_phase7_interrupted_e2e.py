"""Lose an already played segment while FFmpeg is still producing the rest of the film."""

import json
import sys

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import Api, go, sign_in, wait_until
from run_phase7_audio_e2e import (
    FILM, VIDEO, attach_meter, capture, check_position, choose_captions, expect_captions,
    hear, make_subtitled_movie, run_movie_test,
)
from run_phase7_seek_e2e import close_player, observe_jobs


def interrupt(ctx, item_id):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    member = api("POST", "/api/v1/admin/users", {
        "username": "viewer", "display_name": "Viewer", "password": "viewer-test-pass", "is_admin": False,
    })
    permissions = f"/api/v1/admin/users/{member['id']}/permissions"
    api("PUT", permissions, {"permissions": [{
        "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]})
    browser, page, token = sign_in(ctx, "interrupted", "viewer", "viewer-test-pass")
    viewer = Api(ctx["base"], token)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    hear(video, 440)
    video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 7.33; }")
    check_position(video)
    choose_captions(video, "fr")
    sessions, stopped = observe_jobs(page)
    endpoint = "**/api/v1/playback/session"
    with page.expect_response(endpoint) as opened:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    job = opened.value.json()
    assert job["delivery"] == "worker_hls" and opened.value.request.post_data_json["item_id"] == item_id
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    directory = ctx["worker_log"].parent / "worker" / "transcode" / job["session_id"]
    assert b"#EXT-X-ENDLIST" not in viewer("GET", job["stream_url"], raw=True)[2]
    (directory / "seg_00000.m4s").unlink()
    retry = page.get_by_role("button", name="Retry playback")
    retry.wait_for(timeout=60_000)
    wait_until(lambda: not directory.exists(), 3, "failed job cleanup")
    alert = page.get_by_role("alert").inner_text()
    dashboard = "/api/v1/admin/dashboard/now-playing"
    rows = api("GET", dashboard)
    print(f"[failure] Watch: {alert}, dashboard: {[row['state'] for row in rows]}")
    assert "transcode disk" in alert and len(sessions) == 1
    assert len(rows) == 1 and rows[0]["id"] == job["session_id"] and rows[0]["state"] == "failed"
    assert not rows[0].get("transcode_session_id") and rows[0]["decision_reason"] == job["decision_reason"]
    assert rows[0]["transcode_failure"] == alert
    for path in (job["stream_url"], job["native_hls_url"]):
        status, _, body = viewer("GET", path, raw=True)
        assert status == 404 and json.loads(body) == {"code": "transcode_error", "message": alert}
        assert bytes(directory.parent) not in body and token.encode() not in body
    status, _, body = api("GET", job["stream_url"], raw=True)
    assert status == 404 and json.loads(body)["code"] == "not_found"
    assert viewer("GET", dashboard, raw=True)[0] == 403
    assert api("POST", f"/api/v1/admin/dashboard/streams/{job['session_id']}/stop", raw=True)[0] == 404
    admin, panel, _ = sign_in(ctx, "dashboard")
    go(panel, "admin", "dashboard")
    row = panel.get_by_test_id(f"now-playing-{FILM}")
    expect(row).to_contain_text("Failed")
    expect(row).to_contain_text(alert)
    expect(panel.get_by_test_id(f"stop-stream-{FILM}")).to_have_count(0)
    capture(panel, row, "failed-job")
    capture(page, page.get_by_test_id("video-player-modal"), "failed-watch")
    with page.expect_response(endpoint) as replacement:
        retry.press("Enter")
    request = replacement.value.request.post_data_json
    assert request["media_file_id"] == job["media_file_id"] and request["audio_stream_index"] == 2
    assert abs(request["start_position_ms"] - 7330) < 120
    check_position(video)
    expect_captions(video, "fr", "Français: Red", 7, 8)
    attach_meter(video)
    video.evaluate("video => video.play()")
    tone = hear(video, 880)
    rows = api("GET", dashboard)
    assert len(rows) == 1 and rows[0]["transcode_session_id"] == replacement.value.json()["session_id"]
    assert rows[0]["state"] != "failed" and not rows[0].get("transcode_failure")
    expect(row).not_to_contain_text("Failed", timeout=30_000)
    close_player(page, sessions, stopped, 2)
    api("PUT", permissions, {"permissions": []})
    for path in (job["stream_url"], job["native_hls_url"]):
        status, _, body = viewer("GET", path, raw=True)
        assert status == 403 and alert.encode() not in body
    print(f"[ok] retry restored track 2 at {request['start_position_ms']} ms, 1.25x and {tone} Hz; revocation hid the failure")
    browser.close()
    admin.close()


if __name__ == "__main__":
    run_movie_test(make_subtitled_movie, interrupt, pace_hls=True)
