"""Stop one growing conversion at its own output limit and retry with more space."""

import json
import subprocess
import sys
import time
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import go
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, FILM, VIDEO, attach_meter, hear, run_movie_test, sign_in, wait_until
from run_phase7_bitrate_retry_e2e import DASHBOARD, SESSION
from run_phase7_encoder_e2e import SETTINGS
from run_phase7_native_hls_e2e import capped_profile, decode
from run_phase7_seek_e2e import close_player, observe_jobs


def output_limit(ctx, item):
    api = ctx["api"]
    browser, page, token = sign_in(ctx, "output-limit")
    viewer = Api(ctx["base"], token)
    capped_profile(api, token)
    page.reload(wait_until="networkidle")
    admin, panel, _ = sign_in(ctx, "output-admin")
    go(panel, "admin", "settings")
    edit = panel.get_by_test_id("admin-edit-transcode")
    dialog = panel.get_by_test_id("transcode-dialog")
    output = dialog.get_by_role("spinbutton", name="Output per conversion (MiB)")

    def save(value):
        output.fill(value)
        output.press("Enter")
        expect(dialog).to_be_hidden()
        settings = api("GET", SETTINGS)
        assert settings["max_output_mib"] == int(value or 0) and settings["max_concurrent_transcodes"] == 1

    edit.click()
    save("6")
    edit.click()
    expect(output).to_have_value("6")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    sessions, stopped = observe_jobs(page)
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    attach_meter(video)
    hear(video, 880)
    opens = len(sessions)
    job = sessions[-1].json()
    assert "adaptive" in job["decision_reason"] and sessions[-1].request.post_data_json["item_id"] == item
    if opens == 2:
        assert sessions[0].json()["session_id"] in stopped
        assert sessions[0].request.post_data_json["capabilities"] != sessions[1].request.post_data_json["capabilities"]
    else:
        assert opens == 1
    scratch = ctx["worker_log"].parent / "worker" / "transcode"
    directory = scratch / job["session_id"]
    assert (directory / "seg_main_00000.m4s").is_file() and (directory / "seg_low_00000.m4s").is_file()
    print(f"[started] {opens} opens, {job['decision_reason']}")
    save("")
    assert "#EXT-X-ENDLIST" not in (directory / "main.m3u8").read_text()
    started = time.monotonic()
    wait_until(lambda: not directory.exists(), 180, "running conversion cleanup", 0.05)
    elapsed = time.monotonic() - started
    rows = api("GET", DASHBOARD)
    assert len(rows) == 1 and rows[0]["state"] == "failed" and not rows[0].get("transcode_session_id")
    assert rows[0]["id"] == job["session_id"]
    message = rows[0]["transcode_failure"]
    assert "6 MiB limit per conversion" in message and not list(scratch.iterdir()), message
    for path in (job["stream_url"], job["native_hls_url"]):
        status, _, payload = viewer("GET", path, raw=True)
        assert status == 404 and json.loads(payload) == {"code": "transcode_error", "message": message}
    retry = page.get_by_role("button", name="Retry playback")
    retry.wait_for(timeout=30_000)
    expect(page.get_by_role("alert")).to_have_text(message)
    assert len(sessions) == opens
    print(f"[ok] {message} Cleaned up in {elapsed:.2f}s after the settings change.")
    with page.expect_response("**" + SESSION) as replacement:
        retry.press("Enter")
    fresh = replacement.value.json()
    assert fresh["session_id"] != job["session_id"] and "adaptive" in fresh["decision_reason"]
    if not video.evaluate("media => typeof media.tone === 'function'"):
        attach_meter(video)
    video.evaluate("media => media.play()")
    tone = hear(video, 880)
    directory = scratch / fresh["session_id"]
    for name in ("main.m3u8", "low.m3u8"):
        wait_until(lambda: "#EXT-X-ENDLIST" in (directory / name).read_text(), 180, name)
        url = ctx["base"] + urljoin(fresh["native_hls_url"], name)
        decode(url, 880)
        decoded = subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", url, "-map", "0:v:0", "-map", "0:a:0",
            "-f", "null", "-",
        ], capture_output=True, timeout=120)
        assert decoded.returncode == 0 and not decoded.stderr, name
    total = sum(path.stat().st_size for path in directory.iterdir() if path.suffix in (".m4s", ".mp4", ".m3u8"))
    assert total > 6 * 1024 * 1024 and video.evaluate("media => !media.error && media.currentTime > 4")
    close_player(page, sessions, stopped, opens + 1)
    assert not list(scratch.iterdir())
    print(f"[ok] Retry reused the only slot, {total} bytes, both qualities decoded, Chromium played {tone} Hz")
    admin.close()
    browser.close()
    api("PUT", SETTINGS, {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 8, "max_output_mib": 1})
    capabilities = {"containers": ["mkv"], "video_codecs": ["h264"], "audio_codecs": ["aac"],
                    "supports_s3_direct_decrypt": False}
    status, _, body = api("POST", SESSION, {"item_id": item, "capabilities": capabilities}, raw=True)
    assert status == 500 and json.loads(body)["code"] == "transcode_error", status
    assert b"1 MiB limit per conversion" in body and not list(scratch.iterdir())
    capabilities["containers"] = ["mp4"]
    direct = api("POST", SESSION, {"item_id": item, "capabilities": capabilities})
    assert direct["delivery"] == "worker_stream"
    status, _, data = api("GET", direct["stream_url"], raw=True)
    assert status == 200 and data == next((scratch.parent.parent / "media").rglob("*.mp4")).read_bytes()
    print(f"[ok] Over-limit first segment refused before playback, direct play returned all {len(data)} source bytes")


if __name__ == "__main__":
    run_movie_test(lambda media: movie(media, duration=60, gop=48), output_limit, pace_hls=True)
