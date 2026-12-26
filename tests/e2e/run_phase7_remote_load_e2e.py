"""Measure a live worker during competing raw and encrypted MinIO remuxes and scans."""

import json
import shutil
import stat
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from threading import Event
from urllib.parse import urljoin

from run_phase5_web_e2e import import_files, movie_by_title
from run_phase6_web_e2e import sign_in, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_native_hls_e2e import decode
from run_phase7_relay_e2e import encrypted_library
from run_phase7_renewal_e2e import run


MIB = 1024 * 1024
TITLE = "Evening Run"


def sample(pid, scratch):
    # Measure only the worker. The fixture generator, browser, Postgres and
    # FFmpeg have their own processes and would obscure the cost of S3 reads.
    rss = int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)])) * 1024
    used = 0
    for path in scratch.rglob("*"):
        try:
            entry = path.stat()
            if stat.S_ISREG(entry.st_mode):
                used += entry.st_size
        except FileNotFoundError:
            pass  # A segment was published or evicted between listing and stat.
    return rss, used


def first_frame(source, *, seconds=0):
    remote = isinstance(source, bytes)
    return subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror",
        *([] if remote else ["-ss", str(seconds)]), "-i", "pipe:0" if remote else str(source),
        "-frames:v", "1", "-an", "-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1",
    ], input=source if remote else None, stdout=subprocess.PIPE, timeout=120, check=True).stdout


def remux_request(item, seconds):
    return {
        "item_id": item, "start_position_ms": seconds * 1000, "audio_stream_index": 1,
        "capabilities": {"video_codecs": ["h264"], "audio_codecs": ["aac"],
                         "containers": ["mp4"], "supports_s3_direct_decrypt": True},
    }


def open_remux(api, jobs, item, label, seconds, expected):
    started = time.monotonic()
    job = api("POST", "/api/v1/playback/session", remux_request(item, seconds))
    assert job["delivery"] == "worker_hls"
    jobs.callback(api, "DELETE", "/api/v1/transcode/" + job["session_id"])
    assert "remux" in job["decision_reason"]
    assert abs(job["stream_start_ms"] - seconds * 1000) < 50, job["stream_start_ms"]
    playlist = job["stream_url"]

    def get(name):
        status, _, data = api("GET", urljoin(playlist, name), raw=True)
        assert status == 200, status
        return data

    lines = get(playlist).decode().splitlines()
    assert "#EXT-X-ENDLIST" not in lines
    segment = next(name for name in lines if name.endswith(".m4s"))
    frame = first_frame(get("init.mp4") + get(segment))
    elapsed = time.monotonic() - started
    assert frame == expected and len(frame) == 960 * 540 * 3 // 2, (label, seconds, len(frame))
    print(f"[frame] {label}, seek {seconds}s, first decoded frame {elapsed:.3f}s")
    return job


def competing(ctx, raw):
    api = ctx["api"]
    root = ctx["worker_log"].parent
    scratch = root / "worker" / "transcode"
    source, = (root / "media").rglob("*.mp4")
    encrypted = encrypted_library(api)
    copy = root / f"{TITLE} (2024) {{tmdb-77717}}.mp4"
    shutil.copyfile(source, copy)
    browser, page, _ = sign_in(ctx, "concurrent-remux")
    import_files(page, [copy])
    browser.close()
    sealed = wait_until(lambda: movie_by_title(api, TITLE), 120, "encrypted import")["id"]
    for item, protected in [(raw, False), (sealed, True)]:
        def probed():
            file, = api("GET", f"/api/v1/items/{item}")["files"]
            assert file["is_encrypted_s3"] == protected
            return len(file.get("audio_streams", [])) == 2
        wait_until(probed, 120, "two soundtracks")

    api("PUT", "/api/v1/admin/settings/transcode", {
        "max_concurrent_transcodes": 2, "hls_segment_duration_secs": 2,
    })
    frames = {offset: first_frame(source, seconds=offset) for offset in (0, 98)}
    assert frames[0] != frames[98]
    pid = ctx["worker_pid"]
    stopped = Event()
    samples = [sample(pid, scratch)]

    def monitor():
        while not stopped.wait(0.1):
            samples.append(sample(pid, scratch))

    with ThreadPoolExecutor(max_workers=1) as pool:
        task = pool.submit(monitor)
        try:
            for offset in (0, 98, 0, 98):
                with ExitStack() as jobs:
                    a = open_remux(api, jobs, raw, "raw", offset, frames[offset])
                    b = open_remux(api, jobs, sealed, "encrypted", 98 - offset, frames[98 - offset])
                    status, _, body = api("POST", "/api/v1/playback/session", remux_request(sealed, 48), raw=True)
                    assert status == 429, status
                    error = json.loads(body)
                    assert error["code"] == "rate_limited" and "Try again when another conversion finishes" in error["message"]
                    assert {p.name for p in scratch.iterdir()} == {a["session_id"], b["session_id"]}
                    for library in (ctx["library_id"], encrypted):
                        report = api("POST", f"/api/v1/admin/libraries/{library}/scan")
                        assert report["newly_discovered"] == 0 and report["total_objects"] == 1, report
                    for job in (a, b):
                        decode(api.base + job["native_hls_url"], 440)
                wait_until(lambda: not list(scratch.iterdir()), 5, "scratch reclaimed")
                print(f"[stop] worker RSS {sample(pid, scratch)[0] / MIB:.1f} MiB, scratch empty")
        finally:
            stopped.set()
            task.result()
    peak = max(rss for rss, _ in samples)
    disk = max(used for _, used in samples)
    print(f"[load] {len(samples)} samples, {source.stat().st_size / MIB:.1f} MiB per file, "
          f"worker RSS {samples[0][0] / MIB:.1f} to {peak / MIB:.1f} MiB peak, "
          f"combined scratch peak {disk / MIB:.1f} MiB")
    # These brief, paced remuxes overlap for just a few segments. Even together
    # they should never require staging a single full-length source on disk.
    assert 0 < disk < source.stat().st_size, disk


if __name__ == "__main__":
    run(competing, fixture=lambda media: movie(media, duration=120, gop=24), pace_hls=True)
