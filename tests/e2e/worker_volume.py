"""Exercise real out-of-space failures before and during a conversion on a private macOS image."""

import errno
import json
import os
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import urljoin

from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import prepare, run_media_test, wait_until
from run_phase7_native_hls_e2e import decode


def fill(path):
    # Bound writes to the size of the fixture regardless of where it is mounted.
    with path.open("xb", buffering=0) as file:
        try:
            for _ in range(4097):
                file.write(bytes(4096))
        except OSError as error:
            if error.errno != errno.ENOSPC:
                raise
            return file.tell()
    raise AssertionError("Expected ENOSPC on the disposable 16 MiB image")


def exercise(ctx, film, volume):
    api = ctx["api"]
    scratch = volume / "transcode"
    filler = volume / "filler"
    source, = (ctx["worker_log"].parent / "media").rglob("*.mp4")
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    session = "/api/v1/playback/session"
    request = {"item_id": film, "audio_stream_index": 1,
               "capabilities": {"containers": ["mkv"], "video_codecs": ["h264"], "audio_codecs": ["aac"],
                                "supports_s3_direct_decrypt": False}}

    def storage_error(payload):
        assert bytes(volume) not in payload and api.token.encode() not in payload and b"os error" not in payload
        error = json.loads(payload)
        assert error["code"] == "transcode_error" and "free space" in error["message"]
        return error["message"]

    scratch.chmod(0o500)
    try:
        status, _, body = api("POST", session, request, raw=True)
        assert status == 500 and b"write access" in body and bytes(volume) not in body
    finally:
        scratch.chmod(0o700)
    assert not list(scratch.iterdir())
    size = fill(filler)
    for _ in range(2):
        status, _, body = api("POST", session, request, raw=True)
        assert status == 500, status
        storage_error(body)
        assert not list(scratch.iterdir())
    direct = api("POST", session, {"item_id": film, "capabilities": {
        **request["capabilities"], "containers": ["mp4"]}})
    assert direct["delivery"] == "worker_stream"
    assert api("GET", direct["stream_url"], raw=True)[2] == source.read_bytes()
    print(f"[ok] ENOSPC after {size} bytes: refused two conversions and played the original byte for byte")

    filler.unlink()
    playing = api("POST", session, request)
    assert playing["delivery"] == "worker_hls"
    segment = urljoin(playing["stream_url"], "seg_00000.m4s")
    assert api("GET", segment, raw=True)[0] == 200
    fill(filler)
    wait_until(lambda: not list(scratch.iterdir()), 60, "failed conversion cleanup")
    for url in (playing["native_hls_url"], playing["stream_url"], segment):
        status, _, body = api("GET", url, raw=True)
        assert status == 404, status
        message = storage_error(body)
    rows = api("GET", "/api/v1/admin/dashboard/now-playing")
    failed, = [row for row in rows if row["id"] == playing["session_id"]]
    assert failed["state"] == "failed" and failed["transcode_failure"] == message

    filler.unlink()
    retry = api("POST", session, request)
    wait_until(lambda: b"#EXT-X-ENDLIST" in api("GET", retry["stream_url"], raw=True)[2], 120, "recovered HLS")
    decode(api.base + retry["native_hls_url"], 440)
    api("DELETE", "/api/v1/transcode/" + retry["session_id"])
    assert not list(scratch.iterdir())
    print("[ok] Running job failed with storage advice, released its only slot and retried at 440 Hz without restart")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=os.environ["PRISM_TEST_DATA_DIR"]) as tmp:
        image = Path(tmp) / "scratch.dmg"
        volume = Path(tmp) / "mount"
        volume.mkdir()
        subprocess.run(["hdiutil", "create", "-layout", "NONE", "-size", "16m", "-fs", "HFS+",
                        "-volname", "PrismTest", image], check=True)
        subprocess.run(["hdiutil", "attach", "-nobrowse", "-noautoopen", "-private", "-owners", "on",
                        "-mountpoint", volume, image],
                       check=True)
        try:
            run_media_test(lambda folder: movie(folder, duration=8, size="320x180", gop=48), prepare,
                           lambda ctx, film: exercise(ctx, film, volume), pace_hls=True, transcode_dir=volume / "transcode")
        finally:
            # macOS can keep a new volume busy for a while.
            wait_until(lambda: subprocess.run(["hdiutil", "detach", volume]).returncode == 0, 60, "volume to detach", 1)
