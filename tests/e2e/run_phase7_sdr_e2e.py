"""Ask for SDR on one Watch device while the other plays the same HDR original."""

import sys
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import go
from run_phase7_audio_e2e import Api, FILM, VIDEO, prepare, run_media_test, sign_in, wait_until
from run_phase7_encoder_e2e import SETTINGS
from run_phase7_hdr_e2e import check_watch, movie, variants
from run_phase7_mpv_e2e import BRIDGE, SESSION, desktop, native_engine, on_macos
from run_phase7_native_hls_e2e import decode
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_seek_e2e import close_player, observe_jobs
from run_phase7_web_e2e import capture


def play(page):
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    page.wait_for_function("media => !media.paused && media.readyState >= 2 && media.videoWidth && media.currentTime > .3",
                           arg=video.element_handle(), timeout=60_000)
    return video


def direct_play(page, host):
    with page.expect_response(SESSION) as opened:
        video = play(page)
    request = opened.value.request.post_data_json
    assert not request["capabilities"].get("requires_sdr")
    delivery = opened.value.json()["delivery"]
    assert delivery == ("s3_direct" if host else "worker_stream"), delivery
    assert video.evaluate("video => video.videoWidth") == 960
    if host:
        assert host in video.evaluate("video => video.currentSrc")
    print(f"[ok] original VP9 Profile 2 via {delivery}")
    page.get_by_test_id("close-player-btn").click()


def converted(api, sessions, item_id, hdr, frequency):
    assert 1 <= len(sessions) <= 2, len(sessions)
    for response in sessions:
        request = response.request.post_data_json
        assert request["item_id"] == item_id and request["capabilities"]["requires_sdr"]
        job = response.json()
        reason = job["decision_reason"]
        print(f"[open] {reason}")
        assert job["delivery"] == "worker_hls" and f"{hdr} to SDR at the device's request" in reason
    playing = api("GET", "/api/v1/admin/dashboard/now-playing")
    assert any(row["transcode_session_id"] == job["session_id"] and row["decision_reason"] == reason for row in playing)
    variants(api, job["stream_url"], hdr, "vp9" if "VP9" in reason else "h264")
    measured = decode(urljoin(api.base, job["native_hls_url"]), frequency)
    print(f"[audio] {measured} Hz")


def watch(ctx, item_id):
    hdr = "HLG" if ctx["s3_host"] else "HDR10"
    browser, page, token = sign_in(ctx, "convert", touch=True)
    api = Api(ctx["base"], token)
    api("PUT", SETTINGS, {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    go(page, "settings", "watch")
    switch = page.get_by_role("switch", name="Convert HDR to SDR")
    expect(switch).not_to_be_checked()
    switch.press("Space")
    expect(switch).to_be_checked()
    page.reload(wait_until="networkidle")
    go(page, "settings", "watch")
    expect(switch).to_be_checked()
    capture(page, page.get_by_test_id("settings-watch"), "convert")
    other, second, _ = sign_in(ctx, "original")
    direct_play(second, ctx["s3_host"])
    other.close()

    go(page, "watch", "home")
    sessions, stopped = observe_jobs(page)
    video = play(page)
    check_watch(video, hdr, webm=True)
    converted(api, sessions, item_id, hdr, 440)
    before = len(sessions)
    with page.expect_response(SESSION) as swapped:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    page.wait_for_function("media => media.paused && media.readyState >= 2 && !media.seeking && media.currentTime > .2",
                           arg=video.element_handle(), timeout=60_000)
    assert swapped.value.request.post_data_json["audio_stream_index"] == 2
    check_watch(video, hdr, webm=True)
    converted(api, sessions[before:], item_id, hdr, 880)
    close_player(page, sessions, stopped, len(sessions))
    go(page, "settings", "watch")
    page.set_viewport_size({"width": 390, "height": 844})
    switch.tap()
    expect(switch).not_to_be_checked()
    assert page.evaluate("localStorage.getItem('prism.player.sdr')") is None
    page.set_viewport_size({"width": 1400, "height": 900})
    go(page, "watch", "home")
    direct_play(page, ctx["s3_host"])
    info = api("GET", "/api/v1/info")
    assert info.pop("supports_hdr_tone_mapping")
    page.route("**/api/v1/info", lambda route: route.fulfill(json=info))
    with page.expect_response("**/api/v1/info"):
        page.reload(wait_until="networkidle")
        go(page, "settings", "watch")
    expect(page.get_by_test_id("settings-watch")).to_be_visible()
    expect(switch).to_have_count(0)
    browser.close()


def mpv(ctx, item_id):
    with native_engine(ctx["base"]) as send:
        browser, page, token, _ = desktop(ctx, send)
        page.evaluate("localStorage.setItem('prism.player.sdr', 'on')")
        sessions, stopped = observe_jobs(page)
        page.get_by_test_id("detail-play-btn").click()
        stage = page.get_by_test_id("mpv-stage")
        wait_until(lambda: int(stage.get_attribute("data-position-ms")) > 300, 60, "mpv SDR playback")
        assert "hevc" in sessions[0].request.post_data_json["capabilities"]["video_codecs"]
        converted(Api(ctx["base"], token), sessions, item_id, "HDR10", 440)
        close_player(page, sessions, stopped, 1)
        browser.close()


if __name__ == "__main__":
    run_media_test(lambda media: movie(media, "HDR10", webm=True), prepare, watch)
    run_remote(watch, fixture=lambda media: movie(media, "HLG", webm=True))
    if on_macos("SDR conversion in mpv", BRIDGE):
        run_media_test(lambda media: movie(media, "HDR10"), prepare, mpv)
