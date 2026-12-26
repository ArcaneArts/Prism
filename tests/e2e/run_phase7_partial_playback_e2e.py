"""Catch browsers that play only the audio or only the picture of an MP4."""

import subprocess
import sys

sys.dont_write_bytecode = True

from run_phase7_audio_e2e import FILM, VIDEO, attach_meter, hear, prepare, run_media_test, sign_in
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_seek_e2e import observe_jobs


def movie(media, video, audio, *, vp9_format="yuv420p"):
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    picture = ["-c:v", "libx264", "-pix_fmt", "yuv420p10le"] if video == "h264" else [
        "-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-pix_fmt", vp9_format,
    ]
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "color=red:size=320x180:rate=24:duration=16",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=16",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000:duration=16",
        "-map", "0:v", "-map", "1:a", "-map", "2:a", *picture, "-g", "48", "-movflags", "+faststart",
        "-c:a", audio, "-disposition:a:0", "default", "-disposition:a:1", "0", str(folder / f"{folder.name}.mp4"),
    ], check=True)


def watch(ctx, item_id, missing):
    browser, page, _ = sign_in(ctx, "partial")
    sessions, stopped = observe_jobs(page)
    page.evaluate("""seek => {
        window.starts = [];
        document.addEventListener('loadeddata', ({target}) => {
            if (target.dataset.testid === 'prism-video-element') {
                window.starts.push([target.videoWidth, target.webkitAudioDecodedByteCount, target.error?.code]);
                if (seek && window.starts.length === 1) {
                    target.playbackRate = 1.25;
                    target.currentTime = 7.33;
                }
            }
        }, true);
    }""", bool(ctx["s3_host"]))
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for(state="attached")
    page.wait_for_function("window.starts.length > 0", timeout=60_000)
    first = sessions[0].json()
    assert first["delivery"] == ("s3_direct" if ctx["s3_host"] else "worker_stream")
    assert sessions[0].request.post_data_json["item_id"] == item_id
    initial = page.evaluate("window.starts[0]")
    assert initial[2] is None, initial
    start_ms = 0
    if missing:
        assert (initial[0] == 0) == (missing == "picture"), initial
        if ctx["s3_host"]:
            convert = page.get_by_role("button", name="Play through worker")
            convert.wait_for(timeout=30_000)
            assert video.evaluate("video => video.paused") and len(sessions) == 1
            paused_at = video.evaluate("video => video.currentTime")
            convert.press("Enter")
        page.wait_for_function("""limit => window.starts.length > 1 || document.querySelector('video').currentTime > limit""",
                               arg=10 if ctx["s3_host"] else 2, timeout=60_000)
        if len(sessions) != 2:
            state = video.evaluate("video => [video.currentTime, video.videoWidth, video.webkitAudioDecodedByteCount, video.error?.code]")
            raise AssertionError(f"missing {missing}: {len(sessions)} opens, time/width/audio bytes/error = {state}")
        replacement = sessions[1].json()
        assert replacement["delivery"] == "worker_hls" and replacement["media_file_id"] == first["media_file_id"]
        assert sessions[1].request.post_data_json["media_file_id"] == first["media_file_id"]
        start_ms = sessions[1].request.post_data_json["start_position_ms"]
        assert start_ms >= 250
        if ctx["s3_host"]:
            assert start_ms >= 7580 and abs(paused_at * 1000 - start_ms) < 120, (paused_at, start_ms)
        reason = replacement["decision_reason"]
        assert ("copying video" in reason if missing == "sound" else "VP9" in reason), reason
    else:
        reason = first["decision_reason"]
    page.wait_for_function("([video, start]) => video.videoWidth === 320 && !video.paused && video.currentTime > start + .6",
                           arg=[video.element_handle(), start_ms / 1000], timeout=60_000)
    assert video.evaluate("video => video.playbackRate") == (1.25 if ctx["s3_host"] else 1)
    pixel = video.evaluate("""video => {
        const draw = document.createElement('canvas').getContext('2d');
        draw.drawImage(video, 0, 0);
        return [...draw.getImageData(10, 10, 1, 1).data];
    }""")
    assert pixel[0] > 210 and max(pixel[1:3]) < 55, pixel
    attach_meter(video)
    tone = hear(video, 440)
    assert len(sessions) == (2 if missing else 1)
    if missing:
        with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url) as closed:
            page.get_by_test_id("close-player-btn").click()
        assert closed.value.status == 204 and stopped == [replacement["session_id"]]
    browser.close()
    print(f"[ok] {first['delivery']} → {reason}: {len(sessions)} open(s), start {start_ms} ms, red pixel {pixel}, {tone} Hz")


def run(missing, *, remote=False, webkit=False):
    def fixture(media):
        movie(media, "h264" if missing == "picture" or webkit else "vp9",
              "aac" if missing == "sound" or webkit else "libopus")

    def exercise(ctx, item_id):
        watch(ctx, item_id, missing)

    if remote:
        run_remote(exercise, fixture=fixture, link_ttl=None)
    else:
        run_media_test(fixture, prepare, exercise, webkit=webkit)


if __name__ == "__main__":
    for missing_track in ("picture", "sound"):
        run(missing_track)
        run(missing_track, remote=True)
    run(None)
    run(None, webkit=True)
