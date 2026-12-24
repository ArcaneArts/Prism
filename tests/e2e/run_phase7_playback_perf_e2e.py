"""Compare the same movie and browser across all four local playback decisions."""

import json
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from threading import Event

from run_phase4_web_e2e import scrape
from run_phase6_web_e2e import ADMIN_PASSWORD, sign_in, wait_until
from run_phase7_audio_e2e import FILM, VIDEO, attach_meter, hear, run_movie_test
from run_phase7_seek_e2e import observe_jobs


DURATION = 36
SEEK = 26.5
MIB = 1024 * 1024
# Change only what the client advertises. Every response, segment and decoded frame is real.
MODES = {
    "direct": ({}, "direct play"),
    "remux": ({"containers": ["mp4"]}, "remuxing"),
    "audio": ({"max_audio_channels": 2}, "copying video stream and encoding Opus audio"),
    "full": ({"max_bitrate_bps": 1_500_000}, "adaptive VP9"),
}


def fixture(media):
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    path = folder / f"{folder.name}.webm"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=960x540:rate=24,drawbox=w=160:h=160:color=black:t=fill,"
        "drawbox=w=160:h=160:color=red:t=fill:enable='between(t,26,29)'",
        "-f", "lavfi", "-i", "aevalsrc=0|0|0.1*sin(2*PI*880*t)|0|0|0:c=5.1:s=48000",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", str(DURATION),
        "-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "libvpx-vp9", "-g", "48",
        "-deadline", "realtime", "-cpu-used", "8", "-b:v", "2400k", "-c:a", "libopus",
        "-b:a:0", "192k", "-b:a:1", "48k", "-disposition:a:0", "default", "-disposition:a:1", "0",
        str(path),
    ], check=True)
    print(f"[source] {path.stat().st_size / MIB:.2f} MiB, {DURATION}s, VP9, 5.1 Opus")


def media_bytes(ctx):
    status, body = scrape(ctx["base"], ctx["metrics"])
    assert status == 200, status
    result = {}
    for kind in ["stream", "transcode"]:
        result[kind] = sum(int(line.split()[1]) for line in body.splitlines()
                           if line.startswith("prism_bytes_served_total{") and f'kind="{kind}"' in line
                           and 'via_relay="false"' in line)
    return result


def process_usage(worker):
    # Only count the worker and its FFmpeg and supervisor processes. CPU time is a
    # lower bound because a short-lived process can exit between samples.
    rows = subprocess.check_output(["ps", "-axo", "pid=,ppid=,rss=,time=,comm="], text=True)
    processes = {}
    for line in rows.splitlines():
        fields = line.split(None, 4)
        if len(fields) == 5:
            pid, parent, rss, cpu, name = fields
            if int(pid) == worker or name.rsplit("/", 1)[-1] in ("ffmpeg", "prism-worker"):
                processes[int(pid)] = (int(parent), int(rss), cpu)
    included = {worker}
    for _ in range(2):
        included.update(pid for pid, (parent, _, _) in processes.items() if parent in included)
    memory, times = 0, {}
    for pid in included:
        _, rss, cpu = processes[pid]
        memory += rss
        times[pid] = sum(float(n) * 60 ** i for i, n in enumerate(reversed(cpu.split(":"))))
    return memory / 1024, times


def monitor(ctx, stopped, root):
    pid = ctx["worker_pid"]
    peak_rss, times = process_usage(pid)
    initial = times[pid]
    peak_disk = 0
    finished = None
    while not stopped.wait(0.075):
        memory, seconds = process_usage(pid)
        peak_rss = max(peak_rss, memory)
        times.update(seconds)
        size = 0
        ended = 0
        for file in root.glob("*/*"):
            try:
                size += file.stat().st_size
                if file.suffix == ".m3u8" and b"#EXT-X-ENDLIST" in file.read_bytes():
                    ended += 1
            except FileNotFoundError:
                pass
        peak_disk = max(peak_disk, size)
        if finished is None and ended == (2 if ctx["mode"] == "full" else 1):
            finished = time.monotonic()
    return peak_rss, sum(times.values()) - initial, peak_disk / MIB, finished


# Start the clock on the click, including negotiation, worker startup and client buffering.
OBSERVER = """() => {
  window.probe = {stalls: [], frames: 0, seek: 0, bufferWait: 0};
  const p = window.probe;
  document.querySelector('[data-testid="detail-play-btn"]').addEventListener('click',
    () => p.start = performance.now(), {capture: true, once: true});
  document.addEventListener('loadedmetadata', event => {
    const v = event.target;
    if (v.dataset?.testid !== 'prism-video-element' || v.observed) return;
    v.observed = true;
    const sample = (now, frame) => {
      if (!p.frames++) p.first = now - p.start;
      if (p.seeking && Math.abs(frame.mediaTime - p.target) < 0.25) {
        p.seek = now - p.seeking;
        p.seeking = 0;
        p.landed = frame.mediaTime;
      }
      v.requestVideoFrameCallback(sample);
    };
    v.requestVideoFrameCallback(sample);
    v.addEventListener('waiting', () => { if (p.frames && !p.seeking) p.stalls.push(v.currentTime); });
  }, true);
}"""


def pixel(video, red):
    rgb = video.evaluate("""v => {
        const ctx = document.createElement('canvas').getContext('2d');
        ctx.drawImage(v, 0, 0);
        return [...ctx.getImageData(35, 35, 1, 1).data].slice(0, 3);
    }""")
    if red:
        assert rgb[0] > 200 and max(rgb[1:]) < 50, rgb
    else:
        assert max(rgb) < 50, rgb


def compare(ctx, item, mode, caps, reason):
    api = ctx["api"]
    member = api("POST", "/api/v1/admin/users", {
        "username": f"viewer-{mode}", "display_name": mode, "password": ADMIN_PASSWORD, "is_admin": False,
    })
    api("PUT", f"/api/v1/admin/users/{member['id']}/permissions", {"permissions": [{
        "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]})
    browser, page, _ = sign_in(ctx, mode, username=f"viewer-{mode}")
    root = ctx["worker_log"].parent / "worker" / "transcode"
    sessions, stopped = observe_jobs(page)
    requests = []

    def capabilities(route):
        body = route.request.post_data_json
        # Keep the client codec set fixed so the cost of retrying AAC on a browser
        # without AAC support does not get charged to conversion. The channels suite
        # separately exercises the default negotiation and recovery.
        body["capabilities"].update(video_codecs=["vp9"], audio_codecs=["opus"], **caps)
        requests.append(time.monotonic())
        route.continue_(post_data=json.dumps(body))

    try:
        page.route("**/api/v1/playback/session", capabilities)
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").wait_for()
        page.evaluate(OBSERVER)
        before = media_bytes(ctx)
        done = Event()
        with ThreadPoolExecutor(max_workers=1) as pool:
            sampler = pool.submit(monitor, {**ctx, "mode": mode}, done, root)
            try:
                with page.expect_response("**/api/v1/playback/session") as opened:
                    page.get_by_test_id("detail-play-btn").click()
                job = opened.value.json()
                assert job["delivery"] == ("worker_stream" if mode == "direct" else "worker_hls")
                assert opened.value.request.post_data_json["item_id"] == item
                assert reason in job["decision_reason"], job["decision_reason"]
                video = page.get_by_test_id(VIDEO)
                video.wait_for()
                attach_meter(video)
                page.wait_for_function("probe.frames > 0", timeout=15_000)
                tone = hear(video, 880)
                pixel(video, False)
                print(f"[{mode}] {job['decision_reason']}, first frame {page.evaluate('probe.first'):.0f} ms, {tone} Hz")
                for second in [1, 4, 7]:
                    page.wait_for_function("([v,s]) => v.currentTime >= s",
                                           arg=[video.element_handle(), second], timeout=10_000)
                    report = api("POST", f"/api/v1/admin/libraries/{ctx['library_id']}/scan")
                    assert report["newly_discovered"] == 0 and report["total_objects"] == 1, report
                    assert not video.evaluate("v => v.paused")
                # Measure the same buffered seek on fast and slow encoders. A seek past
                # the last generated fragment deliberately replaces the session and is
                # covered separately in run_phase7_seek_e2e.py. Include a full playlist
                # refresh interval after the target so we don't start at the live edge.
                video.evaluate("""(v, target) => {
                    v.pause();
                    probe.target = target;
                    probe.pausedAt = performance.now();
                    probe.initialEnd = v.buffered.length ? v.buffered.end(v.buffered.length - 1) : 0;
                }""", SEEK)
                # Direct storage is seekable by range even when the browser stops
                # reading ahead. Only HLS has a moving end to the generated media.
                if mode != "direct":
                    page.wait_for_function("""v => {
                        for (let i = 0; i < v.buffered.length; i++) {
                            if (v.buffered.start(i) <= probe.target && probe.target + 2 <= v.buffered.end(i)) return true;
                        }
                        return false;
                    }""", arg=video.element_handle(), timeout=30_000)
                video.evaluate("""(v, direct) => {
                    probe.seeking = performance.now();
                    if (!direct) probe.bufferWait = probe.seeking - probe.pausedAt;
                    v.currentTime = probe.target;
                }""", mode == "direct")
                page.wait_for_function("probe.seek > 0", timeout=15_000)
                pixel(video, True)
                assert abs(video.evaluate("v => v.currentTime") - SEEK) < 0.15
                video.evaluate("v => v.play()")
                hear(video, 880)
                page.wait_for_function("v => v.ended", arg=video.element_handle(), timeout=20_000)
                probe = page.evaluate("probe")
                duration, dropped = video.evaluate("v => [v.duration, v.getVideoPlaybackQuality().droppedVideoFrames]")
                assert abs(duration - DURATION) < 0.2, duration
                page.get_by_test_id("close-player-btn").click()
                if mode != "direct":
                    wait_until(lambda: page.wait_for_timeout(20) or len(stopped) == len(sessions),
                               5, "conversion released", interval_s=0)
                    assert sorted(stopped) == sorted(s.json()["session_id"] for s in sessions)
                assert not list(root.glob("*"))
            finally:
                done.set()
                peak, cpu, disk, end = sampler.result()
        after = media_bytes(ctx)
        direct, converted = (after[k] - before[k] for k in ("stream", "transcode"))
        if mode == "direct":
            assert direct > 0 and converted == 0 and disk == 0, (direct, converted, disk)
        else:
            assert converted > 0 and direct == 0 and disk > 0 and end, (direct, converted, disk, end)
        speed = f"{DURATION / (end - requests[0]):.2f}x" if end else "n/a"
        print(f"[{mode}] buffered through {probe['initialEnd']:.3f}s at pause, "
              f"HLS buffer wait {probe['bufferWait']:.0f} ms, "
              f"seek {probe['seek']:.0f} ms to {probe['landed']:.3f}s, {probe['frames']} frames, "
              f"{dropped} dropped, waiting {probe['stalls']}, sessions {len(sessions)}, {speed} to ENDLIST, "
              f"sampled CPU {cpu:.2f}s, peak RSS {peak:.1f} MiB, scratch {disk:.2f} MiB, {direct + converted} bytes")
        # Seven seconds before seeking and 9.5 seconds afterwards at 24 fps.
        assert not probe["stalls"] and probe["frames"] > 24 * 14, probe
        assert len(sessions) == len(requests) == 1
        assert 0 < probe["first"] and 0 < probe["seek"]
        return probe
    finally:
        browser.close()


def exercise(ctx, item, *, paced=False):
    api = ctx["api"]
    ctx["metrics"] = api("PUT", "/api/v1/admin/settings/metrics", {"enabled": True})["token"]
    api("PUT", "/api/v1/admin/settings/transcode", {
        "max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2,
    })
    if paced:
        probe = compare(ctx, item, "full", *MODES["full"])
        assert probe["initialEnd"] < SEEK and probe["bufferWait"] > 0, probe
        print("[ok] The paced encoder filled the target after pause without a second session")
    else:
        for mode, (caps, reason) in MODES.items():
            compare(ctx, item, mode, caps, reason)


if __name__ == "__main__":
    run_movie_test(fixture, exercise)
    run_movie_test(fixture, lambda ctx, item: exercise(ctx, item, paced=True), pace_hls=True)
