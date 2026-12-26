"""Decode known HDR light levels and Rec.709 primary patches through Watch and Cast."""

import base64
import json
import subprocess
import sys
import time
from array import array
from urllib.parse import urljoin, urlsplit

sys.dont_write_bytecode = True

from run_phase7_audio_e2e import Api, FILM, VIDEO, prepare, run_media_test, sign_in, wait_until
from run_phase7_encoder_e2e import SESSION, SETTINGS
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_seek_e2e import close_player, observe_jobs


LIGHT_NITS = [0, 1, 10, 100, 203, 400, 1000]
CHARTS = {
    "HDR10": ("smpte2084", [64, 195, 327, 509, 573, 636, 723],
              [(341, 446, 601), (468, 430, 476), (238, 654, 536)], [0, 11, 70, 181, 210, 229, 244]),
    "HLG": ("arib-std-b67", [64, 149, 287, 616, 721, 816, 940],
            [(321, 418, 688), (535, 352, 423), (192, 775, 528)], [0, 12, 74, 189, 219, 239, 255]),
}


def movie(media, hdr, *, webm=False):
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    path = folder / (folder.name + (".webm" if webm else ".mp4"))
    transfer, gray, primaries, _ = CHARTS[hdr]
    bars = [(level, 512, 512) for level in gray] + primaries
    frame = array("H")
    for plane, divisor in enumerate([1, 2, 2]):
        row = [color[plane] for color in bars for _ in range(96 // divisor)]
        frame.extend(row * (240 // divisor))
    if sys.byteorder != "little":
        frame.byteswap()
    options = f"lossless=1:log-level=error:keyint=24:colorprim=bt2020:transfer={transfer}:colormatrix=bt2020nc"
    if hdr == "HDR10":
        options += ":max-cll=1000,400:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1)"
    codecs = ["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", options, "-tag:v", "hvc1",
              "-c:a", "aac", "-movflags", "+faststart"]
    if webm:
        codecs = ["-c:v", "libvpx-vp9", "-profile:v", "2", "-lossless", "1", "-deadline", "realtime",
                  "-cpu-used", "8", "-row-mt", "1", "-g", "24", "-c:a", "libopus"]
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "yuv420p10le",
        "-video_size", "960x240", "-framerate", "24", "-color_range", "tv", "-color_primaries", "bt2020",
        "-colorspace", "bt2020nc", "-color_trc", transfer, "-i", "pipe:0",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000",
        "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000", "-t", "6",
        "-map", "0:v", "-map", "1:a", "-map", "2:a", "-vf", "loop=loop=-1:size=1:start=0",
        *codecs, str(path),
    ], input=frame.tobytes(), check=True, timeout=120)
    return path


def check_pixels(hdr, pixels, expected):
    assert len(pixels) == 10 and len(expected) == 7
    for nits, level, rgb in zip(LIGHT_NITS, expected, pixels):
        assert max(abs(value - level) for value in rgb) < 10, (hdr, nits, rgb, level)
    for channel, rgb in enumerate(pixels[7:]):
        assert abs(rgb[channel] - expected[3]) < 12, (channel, rgb)
        assert max(value for index, value in enumerate(rgb) if index != channel) < 24, (channel, rgb)


def probe_fragment(fragment):
    probe = subprocess.run([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_streams", "-show_frames",
        "-read_intervals", "%+#8", "-of", "json", "pipe:0",
    ], input=fragment, capture_output=True, check=True, timeout=120)
    return json.loads(probe.stdout)


def check_fragment(fragment, hdr, codec, width):
    data = probe_fragment(fragment)
    stream, = data["streams"]
    assert (stream["codec_name"], stream["width"], stream["pix_fmt"]) == (codec, width, "yuv420p")
    tags = [stream.get(key) for key in ("color_primaries", "color_transfer", "color_space", "color_range")]
    decoded = subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", "pipe:0", "-frames:v", "1",
        "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
    ], input=fragment, capture_output=True, check=True, timeout=120).stdout
    assert len(decoded) == width * stream["height"] * 3
    offsets = [(width * (stream["height"] // 2) + (2 * bar + 1) * width // 20) * 3 for bar in range(10)]
    pixels = [list(decoded[offset:offset + 3]) for offset in offsets]
    print(f"[frame] {hdr} to {codec} {width}: {tags}, gray {[rgb[0] for rgb in pixels[:7]]}, RGB {pixels[7:]}")
    assert tags == ["bt709", "bt709", "bt709", "tv"], tags
    assert data["frames"]
    for info in [stream, *data["frames"]]:
        for side in info.get("side_data_list", []):
            assert not any(key in side["side_data_type"].lower() for key in ("mastering", "content light", "hdr")), side
    check_pixels(hdr, pixels, CHARTS[hdr][3])


def sdr_reference(hdr, webm):
    row = b"".join(bytes([level] * 3) * 32 for level in CHARTS[hdr][3])
    codec = ["-c:v", "libvpx-vp9", "-lossless", "1", "-f", "webm"] if webm else [
        "-c:v", "libx264", "-crf", "5", "-movflags", "frag_keyframe+empty_moov", "-f", "mp4",
    ]
    video = subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
        "-video_size", "224x64", "-framerate", "2", "-i", "pipe:0",
        "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
        "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv",
        *codec, "-",
    ], input=row * 128, capture_output=True, check=True, timeout=120).stdout
    return f"data:video/{codec[-1]};base64," + base64.b64encode(video).decode("ascii")


def check_watch(video, hdr, *, webm=False):
    pixels, expected = video.evaluate("""async (video, source) => {
        video.pause();
        const draw = document.createElement('canvas').getContext('2d');
        function sample(media, count) {
            draw.drawImage(media, 0, 0, count * 30, 100);
            return Array.from({length: count}, (_, index) =>
                [...draw.getImageData(15 + index * 30, 50, 1, 1).data].slice(0, 3));
        }
        const reference = document.createElement('video');
        reference.muted = true;
        reference.src = source;
        await reference.play();
        reference.pause();
        return [sample(video, 10), sample(reference, 7).map(rgb => rgb[0])];
    }""", sdr_reference(hdr, webm))
    print(f"[watch] {hdr} vs SDR {expected}: {pixels}")
    assert expected[0] < 3 and expected[-1] > 240 and expected == sorted(set(expected))
    check_pixels(hdr, pixels, expected)


def check_passthrough(api, item_id, caps, hdr, remote):
    capabilities = {**caps, "video_codecs": ["hevc"]}
    direct = api("POST", SESSION, {"item_id": item_id, "capabilities": capabilities})
    assert direct["delivery"] == ("s3_direct" if remote else "worker_stream")
    assert "tone mapping" not in direct["decision_reason"]
    for audio, reason in [("aac", "remuxing"), ("opus", "copying video")]:
        job = api("POST", SESSION, {"item_id": item_id, "audio_stream_index": 2,
                                    "capabilities": {**capabilities, "audio_codecs": [audio]}})
        try:
            assert job["delivery"] == "worker_hls" and reason in job["decision_reason"]
            assert "tone mapping" not in job["decision_reason"]
            fragment = single_fragment(api, job)
            data = probe_fragment(fragment)
            stream, = data["streams"]
            assert stream["pix_fmt"] == "yuv420p10le" and stream["codec_name"] == "hevc"
            assert stream["color_transfer"] == CHARTS[hdr][0] and stream["color_primaries"] == "bt2020"
            decoded = subprocess.run([
                "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", "pipe:0", "-frames:v", "1",
                "-pix_fmt", "yuv420p10le", "-f", "rawvideo", "-",
            ], input=fragment, capture_output=True, check=True, timeout=120).stdout
            gray = [int.from_bytes(decoded[pos:pos + 2], "little") for pos in range(96, 7 * 192, 192)]
            assert gray == CHARTS[hdr][1], gray
            print(f"[copy] {hdr} {job['decision_reason']}: {gray}")
        finally:
            api("DELETE", "/api/v1/transcode/" + job["session_id"])


def single_fragment(api, job):
    playlist = job["stream_url"]
    wait_until(lambda: b"#EXT-X-ENDLIST" in api("GET", playlist, raw=True)[2], 120, "complete HLS output")
    return b"".join(api("GET", urljoin(playlist, name), raw=True)[2] for name in ["init.mp4", "seg_00000.m4s"])


def variants(api, master, hdr, codec):
    def fetch(name):
        status, _, data = api("GET", urljoin(master, name), raw=True)
        assert status == 200 and data, (name, status)
        return data

    playlist = fetch("index.m3u8").decode().splitlines()
    for variant, width in [("main", 960), ("low", 480)]:
        name = f"{variant}.m3u8"
        assert name in playlist
        wait_until(lambda: b"#EXT-X-ENDLIST" in fetch(name), 120, "complete HDR conversion")
        check_fragment(fetch(f"init_{variant}.mp4") + fetch(f"seg_{variant}_00000.m4s"), hdr, codec, width)


def exercise(ctx, item_id):
    api = ctx["api"]
    hdr = "HLG" if ctx["s3_host"] else "HDR10"
    file = api("GET", f"/api/v1/items/{item_id}")["files"][0]
    assert (file["hdr_format"], file["video_codec"]) == (hdr, "hevc"), (file["hdr_format"], file["video_codec"])
    limits = {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2}
    caps = {"containers": ["mp4"], "audio_codecs": ["aac"], "supports_s3_direct_decrypt": True}
    check_passthrough(api, item_id, caps, hdr, ctx["s3_host"])
    for codec, preference in [("h264", "software"), ("h264", "prefer_nvenc"), ("vp9", "auto")]:
        api("PUT", SETTINGS, {**limits, "hw_accel_preference": preference})
        started = time.monotonic()
        job = api("POST", SESSION, {"item_id": item_id, "start_position_ms": 1250,
                                    "capabilities": {**caps, "video_codecs": [codec]}})
        print(f"[open] {time.monotonic() - started:.3f}s: {job['decision_reason']}")
        try:
            assert job["stream_start_ms"] == 1250 and job["delivery"] == "worker_hls"
            if preference == "prefer_nvenc":
                assert "NVENC" in job["decision_reason"]
            assert api("GET", urljoin(job["stream_url"], "hdr-to-sdr.cube"), raw=True)[0] in (400, 404)
            variants(api, job["stream_url"], hdr, codec)
            assert f"{hdr} to SDR" in job["decision_reason"]
            playing = api("GET", "/api/v1/admin/dashboard/now-playing")
            assert any(row["decision_reason"] == job["decision_reason"] for row in playing)
        finally:
            api("DELETE", "/api/v1/transcode/" + job["session_id"])

    capped = api("POST", SESSION, {"item_id": item_id, "capabilities": {
        **caps, "video_codecs": ["h264"], "max_bitrate_bps": 900_000,
    }})
    try:
        assert "adaptive" not in capped["decision_reason"] and "libx264" in capped["decision_reason"]
        check_fragment(single_fragment(api, capped), hdr, "h264", 854)
    finally:
        api("DELETE", "/api/v1/transcode/" + capped["session_id"])

    link = api("POST", "/api/v1/cast/links", {"item_id": item_id, "receiver": "chromecast"})
    try:
        variants(Api(api.base), urlsplit(link["url"]).path, hdr, "h264")
    finally:
        api("DELETE", f"/api/v1/cast/links/{link['id']}")

    browser, page, _ = sign_in(ctx, "hdr")
    sessions, stopped = observe_jobs(page)
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    page.wait_for_function("media => !media.paused && media.readyState >= 2 && media.currentTime > .3",
                           arg=video.element_handle(), timeout=60_000)
    check_watch(video, hdr)
    session = sessions[0].json()
    reason = session["decision_reason"]
    print(f"[watch] {reason}")
    assert f"{hdr} to SDR" in reason
    variants(Api(api.base), session["native_hls_url"], hdr, "h264")
    close_player(page, sessions, stopped, 1)
    browser.close()
    scratch = ctx["worker_log"].parent / "worker" / "transcode"
    wait_until(lambda: not list(scratch.iterdir()), 5, "HDR scratch cleanup")


if __name__ == "__main__":
    run_media_test(lambda media: movie(media, "HDR10"), prepare, exercise, webkit=True)
    run_remote(exercise, fixture=lambda media: movie(media, "HLG"), webkit=True)
