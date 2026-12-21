"""Play worker HLS without a bearer header on a native WebKit media element."""

import os
import subprocess
import sys
from array import array
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from run_phase6_web_e2e import go
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, FILM, VIDEO, prepare, run_media_test, sign_in
from run_phase7_listen_e2e import SONGS, library, tracks


def media(folder):
    movie(folder)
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


def native(ctx, prepared):
    film, song = prepared
    api = ctx["api"]
    receiver = Api(api.base)
    browser, page, token = sign_in(ctx, "native-hls")
    page.add_init_script("""for (const name of ['MediaSource', 'ManagedMediaSource', 'WebKitMediaSource']) {
        Object.defineProperty(window, name, { value: undefined });
    }""")
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": 2_000_000, "pin": None,
    })
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None}, token=token)
    page.reload(wait_until="networkidle")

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


if __name__ == "__main__":
    os.environ["RUST_LOG"] = "prism_worker_lib=debug,tower_http=debug"
    run_media_test(media, items, native, webkit=True)
