"""Play center-channel dialogue through Watch and Listen with the device stereo switch."""

import subprocess
import sys
from array import array
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import Api, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import FILM, VIDEO, attach_meter, capture, hear, run_movie_test
from run_phase7_listen_e2e import SESSION, attach_listen_meter
from run_phase7_renewal_e2e import SONG, run as run_remote
from run_phase7_seek_e2e import observe_jobs


def fixture(media):
    film = media / "Movies" / f"{FILM} (2024)"
    music = media / "Music" / "Blue Shoal" / "Shorelines"
    for folder in (film, music):
        folder.mkdir(parents=True)
    center = ["-f", "lavfi", "-i", "aevalsrc=0|0|0.1*sin(2*PI*880*t)|0|0|0:c=5.1:s=48000:d=24"]
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24:duration=24",
        *center, "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=24",
        "-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "libvpx-vp9", "-g", "48", "-deadline", "realtime",
        "-cpu-used", "8", "-b:v", "240k", "-c:a", "libopus", "-b:a:0", "192k", "-b:a:1", "48k",
        "-disposition:a:0", "default", "-disposition:a:1", "0", str(film / f"{film.name}.webm"),
    ], check=True)
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", *center, "-c:a", "flac", "-metadata", f"title={SONG}",
        "-metadata", "album=Shorelines", "-metadata", "artist=Blue Shoal", "-metadata", "track=1",
        str(music / f"01 {SONG}.flac"),
    ], check=True)


def verify_mix(api, sessions, item_id):
    assert 1 <= len(sessions) <= 2, len(sessions)
    for response in sessions:
        request = response.request.post_data_json
        assert request["capabilities"]["max_audio_channels"] == 2 and request["item_id"] == item_id
        job = response.json()
        reason = job["decision_reason"]
        assert job["delivery"] == "worker_hls" and "mixing 6 channels to stereo" in reason, reason
        assert job["media_file_id"] == sessions[0].json()["media_file_id"]
    streams = api("GET", "/api/v1/admin/dashboard/now-playing")
    assert any(row["transcode_session_id"] == job["session_id"] and row["decision_reason"] == reason for row in streams)
    fragment = bytearray()
    for part in ("init.mp4", "seg_00000.m4s"):
        status, _, data = api("GET", urljoin(job["stream_url"], part), raw=True)
        assert status == 200, (part, status)
        fragment.extend(data)
    probe = subprocess.run([
        "ffprobe", "-v", "error", "-select_streams", "a", "-show_entries", "stream=channels", "-of", "csv=p=0", "pipe:0",
    ], input=fragment, capture_output=True, check=True, timeout=120)
    assert probe.stdout.strip() == b"2", probe.stdout
    pcm = subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", "pipe:0", "-ss", "0.2", "-t", "1", "-map", "0:a:0",
        "-ar", "48000", "-f", "s16le", "-",
    ], input=fragment, capture_output=True, check=True, timeout=120)
    samples = array("h", pcm.stdout)
    assert len(samples) == 96_000, len(samples)
    for side in (samples[::2], samples[1::2]):
        peaks = sum(left <= 0 < right for left, right in zip(side, side[1:]))
        assert abs(peaks - 880) <= 3 and max(side) > 300, (peaks, max(side))
    print(f"[ok] {reason}: decoded 880 Hz on both sides after {len(sessions)} open(s)")


def play_movie(page, *, direct_s3=False):
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    if direct_s3:
        page.wait_for_function("video => video.currentTime > 0.5 && video.webkitAudioDecodedByteCount > 0 && !video.paused",
                               arg=video.element_handle(), timeout=60_000)
    else:
        attach_meter(video)
        hear(video, 880)
    return video


def exercise(ctx, item_id):
    song = wait_until(lambda: listen_item(ctx["api"], "track", SONG), 120, "surround song")
    browser, page, token = sign_in(ctx, "stereo", touch=True)
    api = Api(ctx["base"], token)
    go(page, "settings", "general")
    stereo = page.get_by_test_id("settings-stereo")
    expect(stereo).not_to_be_checked()
    stereo.press("Space")
    expect(stereo).to_be_checked()
    page.reload(wait_until="networkidle")
    go(page, "settings", "general")
    expect(stereo).to_be_checked()
    capture(page, page.get_by_test_id("settings-general"), "channels")
    other, second, _ = sign_in(ctx, "surround")
    with second.expect_response(SESSION) as default:
        play_movie(second, direct_s3=bool(ctx["s3_host"]))
    direct = "s3_direct" if ctx["s3_host"] else "worker_stream"
    assert default.value.json()["delivery"] == direct
    assert default.value.request.post_data_json["capabilities"].get("max_audio_channels") is None
    second.get_by_test_id("close-player-btn").click()
    other.close()
    print(f"[ok] separate device retained {direct}")

    sessions, stopped = observe_jobs(page)
    go(page, "watch", "home")
    video = play_movie(page)
    verify_mix(api, sessions, item_id)
    mixed = sessions[-1].json()["session_id"]
    video.evaluate("video => { video.currentTime = 7.33; }")
    page.wait_for_function("video => video.currentTime > 7.4 && !video.seeking && !video.paused",
                           arg=video.element_handle(), timeout=60_000)
    hear(video, 880)
    with page.expect_response(SESSION) as alternate:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    hear(video, 440)
    assert "remux" in alternate.value.json()["decision_reason"]
    assert alternate.value.request.post_data_json["start_position_ms"] >= 7230 and mixed in stopped
    assert video.evaluate("video => video.currentTime") >= 7.23
    with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
        page.get_by_test_id("close-player-btn").click()
    print(f"[ok] remuxed 440 Hz mono track at {alternate.value.request.post_data_json['start_position_ms']} ms")

    sessions.clear()
    attach_listen_meter(page)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    page.get_by_test_id(f"track-row-{SONG}").get_by_role("button", name=f"Play {SONG}").click()
    audio = page.get_by_test_id("prism-audio-element")
    hear(audio, 880)
    verify_mix(api, sessions, song["id"])
    go(page, "settings", "general")
    count = len(sessions)
    page.set_viewport_size({"width": 390, "height": 844})
    stereo.tap()
    expect(stereo).not_to_be_checked()
    assert page.evaluate("localStorage.getItem('prism.player.stereo')") is None
    hear(audio, 880)
    assert len(sessions) == count
    page.set_viewport_size({"width": 1400, "height": 900})
    go(page, "watch", "home")
    with page.expect_response(SESSION) as reset:
        play_movie(page, direct_s3=bool(ctx["s3_host"]))
    assert reset.value.json()["delivery"] == direct
    page.get_by_test_id("close-player-btn").click()
    print(f"[ok] touch reset kept music playing and restored {direct} on next open")
    go(page, "settings", "general")
    page.evaluate("""() => {
        const save = Storage.prototype.setItem;
        Storage.prototype.setItem = function(key, value) {
            if (key === 'prism.player.stereo') throw new DOMException('Full', 'QuotaExceededError');
            save.call(this, key, value);
        };
    }""")
    stereo.click()
    expect(page.get_by_text("Couldn't save. This change lasts until you reload.", exact=True)).to_be_visible()
    go(page, "settings", "watch")
    go(page, "settings", "general")
    expect(stereo).to_be_checked()
    page.reload(wait_until="networkidle")
    go(page, "settings", "general")
    expect(stereo).not_to_be_checked()
    info = api("GET", "/api/v1/info")
    assert info.pop("supports_audio_channel_limit")
    page.route("**/api/v1/info", lambda route: route.fulfill(json=info))
    with page.expect_response("**/api/v1/info") as legacy:
        page.reload(wait_until="networkidle")
        go(page, "settings", "general")
    assert "supports_audio_channel_limit" not in legacy.value.json()
    expect(page.get_by_test_id("settings-general")).to_be_visible()
    expect(stereo).to_have_count(0)
    browser.close()


if __name__ == "__main__":
    if "--s3" in sys.argv:
        run_remote(exercise, fixture=fixture)
    else:
        run_movie_test(fixture, exercise)
