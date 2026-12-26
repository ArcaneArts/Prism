"""Check actual H.264 attempts, adaptive output, startup recovery and dashboard reporting."""

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from unittest.mock import patch
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import go, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, FILM, run_movie_test, sign_in
from run_phase7_native_hls_e2e import decode
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_web_e2e import capture


VT = "h264_videotoolbox"
CPU = "libx264"
HARDWARE = {"nvenc": "NVENC", "qsv": "Quick Sync", "amf": "AMF", "vaapi": "VAAPI", "videotoolbox": "VideoToolbox"}
SESSION = "/api/v1/playback/session"
SETTINGS = "/api/v1/admin/settings/transcode"


def install_wrapper(root):
    wrapper = root / "ffmpeg"
    wrapper.write_text(f"""#!{sys.executable}
import os, sys
from pathlib import Path
binary = {shutil.which('ffmpeg')!r}
root = Path(__file__).parent
args = sys.argv[1:]
if ('-f', 'hls') in zip(args, args[1:]):
    index = args.index('-c:v') + 1
    encoder = args[index]
    options = dict(zip(args, args[1:]))
    if encoder == 'h264_vaapi':
        assert args.index('-init_hw_device') < args.index('-i')
        assert options['-init_hw_device'] == 'vaapi=prism' and options['-filter_hw_device'] == 'prism'
        assert options['-filter:v:0'] == 'format=nv12,hwupload'
        assert options['-filter:v:1'].startswith('scale=') and options['-filter:v:1'].endswith(',format=nv12,hwupload')
        assert '-pix_fmt' not in args
    elif encoder == 'h264_qsv':
        assert args.index('-init_hw_device') < args.index('-i')
        assert options['-init_hw_device'] == 'qsv=prism:hw_any'
    else:
        assert '-init_hw_device' not in args and not any('hwupload' in arg for arg in args)
    if encoder in ('h264_qsv', 'h264_amf', 'h264_nvenc'):
        assert options['-pix_fmt'] == 'nv12'
        assert options['-forced-idr' if encoder == 'h264_nvenc' else '-forced_idr'] == '1'
    if encoder == 'h264_videotoolbox':
        assert options['-allow_sw'] == '0'
    with (root / 'attempts').open('a') as log:
        print(encoder, file=log)
    mode = (root / 'mode').read_text()
    if encoder.startswith('h264_'):
        if mode.startswith('over-limit-'):
            # Pad one quality of real output before the worker has published this attempt.
            import shutil, signal, struct
            for path in (root / 'baseline').iterdir():
                if path.name != 'index.m3u8':
                    shutil.copyfile(path, path.name)
            variant = 'main' if mode == 'over-limit-growing' else 'low'
            with Path(f'seg_{{variant}}_00000.m4s').open('ab') as segment:
                segment.write(struct.pack('>I4s', 1_000_008, b'free') + bytes(1_000_000))
            if mode == 'over-limit-growing':
                for name in ['main.m3u8', 'low.m3u8']:
                    path = Path(name)
                    path.write_text(path.read_text().replace('#EXT-X-ENDLIST', ''))
            shutil.copyfile(root / 'baseline/index.m3u8', 'index.m3u8')
            if mode == 'over-limit-growing':
                signal.pause()
            sys.exit(0)
        if mode == 'denied-device':
            print('Device creation failed: -13.', file=sys.stderr)
            print("Failed to set value 'vaapi=prism' for option 'init_hw_device': Permission denied", file=sys.stderr)
            sys.exit(1)
        if mode == 'denied-input':
            print('Error opening input file private-test-path: Permission denied', file=sys.stderr)
            sys.exit(1)
        if mode == 'missing':
            Path('seg_low_99999.m4s.tmp').write_bytes(b'partial')
            Path('main.m3u8').write_bytes(b'partial')
            args[index] = 'unavailable_hardware_encoder'
        if mode == 'storage':
            print('No space left on device: private-test-path', file=sys.stderr)
            sys.exit(1)
        if mode == 'timeout':
            import signal
            signal.pause()
        if mode == 'interrupt':
            (root / 'pid').write_text(str(os.getpid()))
            start = args.index('-i')
            args[start:start] = ['-readrate', '2']
    elif mode == 'missing' or mode.startswith('over-limit-'):
        assert [file.name for file in Path.cwd().iterdir()] == ['.prism-hls']
    elif mode == 'software':
        start = args.index('-i')
        args[start:start] = ['-readrate', '1']
os.execv(binary, [binary, *args])
""")
    wrapper.chmod(0o700)


def verify_output(api, job, limit):
    assert job["stream_start_ms"] == 6250 and "adaptive" in job["decision_reason"]
    master = job["stream_url"]
    assert Api(api.base)("GET", master, raw=True)[0] == 401
    assert b"main.m3u8" in api("GET", master, raw=True)[2]
    timings = []
    for variant, width in [("main", 960), ("low", 480)]:
        def fetch(name):
            status, _, payload = api("GET", urljoin(master, name), raw=True)
            assert status == 200, (name, status)
            return payload

        name = f"{variant}.m3u8"
        wait_until(lambda: b"#EXT-X-ENDLIST" in fetch(name), 120, "complete adaptive output")
        playlist = fetch(name).decode().splitlines()
        lengths = [float(line[8:].split(",")[0]) for line in playlist if line.startswith("#EXTINF:")]
        assert len(lengths) == 5 and abs(sum(lengths) - 17.75) < 0.1, lengths
        assert decode(api.base + urljoin(job["native_hls_url"], name), 440)
        init = fetch(f"init_{variant}.mp4")
        starts = []
        sizes = []
        for segment in [line for line in playlist if line.endswith(".m4s")]:
            media = fetch(segment)
            sizes.append(len(media))
            fragment = init + media
            probe = subprocess.run([
                "ffprobe", "-v", "error", "-show_entries", "stream=codec_name,width,start_time:packet=stream_index,flags",
                "-of", "json", "pipe:0",
            ], input=fragment, capture_output=True, check=True, timeout=120)
            data = json.loads(probe.stdout)
            video, audio = data["streams"]
            assert (video["codec_name"], video["width"], audio["codec_name"]) == ("h264", width, "aac")
            assert "K" in next(packet["flags"] for packet in data["packets"] if packet["stream_index"] == 0)
            starts.append(float(video["start_time"]))
            assert abs(starts[-1] - float(audio["start_time"])) < 0.1, (video, audio)
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", "pipe:0", "-f", "null", "-"],
                           input=fragment, check=True, timeout=120)
        assert len(starts) == len(lengths)
        if limit is not None:
            # The policy counts a tail under two seconds with the preceding fragment.
            rates = [8 * size / seconds for size, seconds in zip(sizes, lengths)]
            if lengths[-1] < 2:
                rates[-1] = 8 * sum(sizes[-2:]) / sum(lengths[-2:])
            assert max(rates) <= limit, (variant, rates, limit)
            print(f"[rate] {variant}: peak {max(rates):.0f} bps including audio and fMP4, cap {limit}")
        timings.append(starts)
    assert timings[0] == timings[1], timings
    print(f"[ok] 440 Hz at 6.25s, independent 960/480 H.264 fragments at {timings[0]}")


def exercise(ctx, item, root, required):
    api = ctx["api"]
    scratch = ctx["worker_log"].parent / "worker" / "transcode"
    request = {"item_id": item, "audio_stream_index": 1, "start_position_ms": 6250,
               "capabilities": {"containers": ["mp4"], "audio_codecs": ["aac"], "video_codecs": ["h264"],
                                "supports_s3_direct_decrypt": False}}
    limits = {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 4}
    api("PUT", SETTINGS, limits)

    def attempts():
        return (root / "attempts").read_text().splitlines()

    def start(mode):
        (root / "mode").write_text(mode)
        (root / "attempts").write_text("")
        started = time.monotonic()
        job = api("POST", SESSION, request)
        print(f"[open] {mode}: {attempts()} in {time.monotonic() - started:.3f}s, {job['decision_reason']}")
        return job

    def finish(job):
        api("DELETE", "/api/v1/transcode/" + job["session_id"])
        assert not list(scratch.iterdir())
        assert api("GET", job["stream_url"], raw=True)[0] == 404

    def verify(job, expected):
        assert attempts() == expected, attempts()
        reason = job["decision_reason"]
        assert expected[-1] in reason and ("fallback" in reason) == (len(expected) == 2), reason
        if expected[0] != CPU:
            assert HARDWARE[expected[0].removeprefix("h264_")] in reason, reason
        streams = api("GET", "/api/v1/admin/dashboard/now-playing")
        assert len(streams) == 1 and streams[0]["transcode_session_id"] == job["session_id"]
        assert streams[0]["decision_reason"] == reason
        verify_output(api, job, request["capabilities"].get("max_bitrate_bps"))

    automatic = start("auto")
    if "videotoolbox" in required:
        assert attempts() == [VT], attempts()
    if sys.platform == "darwin":
        assert attempts() in [[VT], [VT, CPU]], attempts()
    else:
        assert attempts() == [CPU], attempts()
    hardware = attempts() == [VT]
    verify(automatic, attempts())
    finish(automatic)
    browser, page, _ = sign_in(ctx, "encoder")
    go(page, "admin", "settings")
    edit = page.get_by_test_id("admin-edit-transcode")
    edit.click()
    dialog = page.get_by_test_id("transcode-dialog")
    encoder = dialog.get_by_role("combobox", name="H.264 encoder")
    expect(encoder).to_have_value("auto")
    encoder.select_option("software")
    dialog.get_by_role("button", name="Save").click()
    expect(dialog).to_be_hidden()
    assert api("GET", SETTINGS)["hw_accel_preference"] == "software"
    software = start("software")
    edit.click()
    dialog.get_by_role("button", name="Reset defaults").click()
    expect(dialog).to_be_hidden()
    assert api("PUT", SETTINGS, limits)["hw_accel_preference"] == "auto"
    status, _, playlist = api("GET", urljoin(software["stream_url"], "main.m3u8"), raw=True)
    assert status == 200 and b"#EXT-X-ENDLIST" not in playlist
    verify(software, [CPU])
    finish(software)
    print("[ok] Admin selected libx264, then reset during encoding without interrupting playback")
    for backend in HARDWARE:
        preference = f"prefer_{backend}"
        edit.click()
        encoder.select_option(preference)
        dialog.get_by_role("button", name="Save").click()
        expect(dialog).to_be_hidden()
        assert api("GET", SETTINGS)["hw_accel_preference"] == preference
        explicit = start(preference)
        codec = f"h264_{backend}"
        assert attempts() in [[codec], [codec, CPU]], attempts()
        if backend in required:
            assert attempts() == [codec], (backend, attempts())
        verify(explicit, attempts())
        finish(explicit)
    api("PUT", SETTINGS, {**limits, "hw_accel_preference": "prefer_vaapi"})
    denied = start("denied-device")
    verify(denied, ["h264_vaapi", CPU])
    finish(denied)
    for mode, hint in [("denied-input", b"permissions"), ("storage", b"free space")]:
        (root / "mode").write_text(mode)
        (root / "attempts").write_text("")
        status, _, payload = api("POST", SESSION, request, raw=True)
        assert status == 500 and hint in payload and b"private-test-path" not in payload, status
        assert attempts() == ["h264_vaapi"] and not list(scratch.iterdir())
    print("[ok] retried device denial but not input denial or full storage")
    api("PUT", SETTINGS, {**limits, "hw_accel_preference": "auto"})
    if sys.platform == "darwin":
        fallback = start("missing")
        verify(fallback, [VT, CPU])
        go(page, "admin", "dashboard")
        row = page.get_by_test_id(f"now-playing-{FILM}")
        expect(row).to_contain_text(fallback["decision_reason"])
        capture(page, row, "encoder")
        finish(fallback)
        (root / "mode").write_text("storage")
        (root / "attempts").write_text("")
        status, _, payload = api("POST", SESSION, request, raw=True)
        assert status == 500 and b"free space" in payload and b"private-test-path" not in payload, status
        assert attempts() == [VT] and not list(scratch.iterdir())
        timed_out = start("timeout")
        verify(timed_out, [VT, CPU])
        finish(timed_out)
        if hardware:
            live = start("interrupt")
            assert attempts() == [VT]
            os.kill(int((root / "pid").read_text()), signal.SIGKILL)
            wait_until(lambda: not list(scratch.iterdir()), 5, "interrupted encoder cleanup")
            assert attempts() == [VT] and api("GET", live["stream_url"], raw=True)[0] == 404
            streams = api("GET", "/api/v1/admin/dashboard/now-playing")
            assert len(streams) == 1 and streams[0]["id"] == live["session_id"]
            assert streams[0]["state"] == "failed" and not streams[0].get("transcode_session_id")
            assert streams[0]["decision_reason"] == live["decision_reason"]
            assert streams[0]["transcode_failure"].startswith("Conversion stopped:")
            assert str(root) not in streams[0]["transcode_failure"]
            assert not streams[0].get("last_heartbeat_at")
            print("[ok] no retry after publication or storage failure")
    browser.close()
    api("PUT", SETTINGS, {**limits, "hw_accel_preference": "prefer_nvenc"})
    request["capabilities"]["max_bitrate_bps"] = 2_000_000
    capped = start("capped")
    verify(capped, [CPU])
    baseline = root / "baseline"
    baseline.mkdir()
    for path in (scratch / capped["session_id"]).iterdir():
        if path.suffix in (".m4s", ".mp4", ".m3u8"):
            shutil.copyfile(path, baseline / path.name)
    finish(capped)
    for preference in ["prefer_videotoolbox", "auto"]:
        api("PUT", SETTINGS, {**limits, "hw_accel_preference": preference})
        capped = start(f"capped-{preference}")
        if preference == "auto" and sys.platform != "darwin":
            verify(capped, [CPU])
        else:
            assert attempts() in [[VT], [VT, CPU]], attempts()
            if "videotoolbox" in required:
                assert attempts() == [VT], attempts()
            verify(capped, attempts())
        finish(capped)
    api("PUT", SETTINGS, {**limits, "hw_accel_preference": "prefer_videotoolbox"})
    for mode in ["over-limit-growing", "over-limit-complete"]:
        recovered = start(mode)
        verify(recovered, [VT, CPU])
        assert "exceeded the bitrate limit" in recovered["decision_reason"]
        finish(recovered)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--require-videotoolbox", action="store_true")
    parser.add_argument("--require-hardware", choices=HARDWARE, action="append", default=[])
    parser.add_argument("--s3", action="store_true")
    options = parser.parse_args()
    if options.require_videotoolbox:
        options.require_hardware.append("videotoolbox")
    with tempfile.TemporaryDirectory(dir=os.environ.get("PRISM_TEST_DATA_DIR")) as folder:
        root = Path(folder)
        install_wrapper(root)
        with patch.dict(os.environ, PATH=f"{root}{os.pathsep}{os.environ['PATH']}"):
            def fixture(media):
                return movie(media, duration=24, gop=60, video="mpeg4")

            def check(ctx, item):
                exercise(ctx, item, root, options.require_hardware)

            if options.s3:
                run_remote(check, fixture=fixture)
            else:
                run_movie_test(fixture, check)
