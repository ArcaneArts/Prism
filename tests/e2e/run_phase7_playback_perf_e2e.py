"""Compare the same movie and browser across all four local playback decisions."""

import json
import select
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPConnection
from threading import Event
from urllib.parse import urljoin, urlsplit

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
      if (!p.frames) p.first = now - p.start;
      // A busy page merges callbacks. The browser counts every frame it showed.
      p.frames = frame.presentedFrames;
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


def new_viewer(ctx, name):
    """Sign in someone who has watched nothing, so the film starts at the beginning."""
    api = ctx["api"]
    member = api("POST", "/api/v1/admin/users", {
        "username": f"viewer-{name}", "display_name": name, "password": ADMIN_PASSWORD, "is_admin": False,
    })
    api("PUT", f"/api/v1/admin/users/{member['id']}/permissions", {"permissions": [{
        "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]})
    return sign_in(ctx, name, username=f"viewer-{name}")


def compare(ctx, item, mode, caps, reason, *, late_end=False):
    api = ctx["api"]
    browser, page, _ = new_viewer(ctx, mode)
    root = ctx["worker_log"].parent / "worker" / "transcode"
    sessions, stopped = observe_jobs(page)
    requests = []
    final_buffer = []

    def finish_playlist(route):
        # A final reload can arrive after the last Opus packet has extended
        # MediaSource beyond the file duration. Preserve every real segment.
        response = route.fetch()
        body = response.body()
        if b"#EXT-X-ENDLIST" in body:
            end = page.get_by_test_id(VIDEO).evaluate(
                "v => v.buffered.length ? v.buffered.end(v.buffered.length - 1) : 0")
            if end < DURATION - 0.1:
                body = body.replace(b"#EXT-X-ENDLIST", b"")
            else:
                final_buffer.append(end)
        route.fulfill(response=response, body=body)

    def capabilities(route):
        body = route.request.post_data_json
        # Keep the client codec set fixed so the cost of retrying AAC on a browser
        # without AAC support does not get charged to conversion. The channels suite
        # separately exercises the default negotiation and recovery.
        body["capabilities"].update(video_codecs=["vp9"], audio_codecs=["opus"], **caps)
        requests.append(time.monotonic())
        route.continue_(post_data=json.dumps(body))

    try:
        if late_end:
            page.route("**/transcode/**/main.m3u8*", finish_playlist)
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
                page.wait_for_function("probe.frames > 0", timeout=60_000)
                tone = hear(video, 880)
                pixel(video, False)
                print(f"[{mode}] {job['decision_reason']}, first frame {page.evaluate('probe.first'):.0f} ms, {tone} Hz")
                for second in [1, 4, 7]:
                    page.wait_for_function("([v,s]) => v.currentTime >= s",
                                           arg=[video.element_handle(), second], timeout=30_000)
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
                    }""", arg=video.element_handle(), timeout=120_000)
                video.evaluate("""(v, direct) => {
                    probe.seeking = performance.now();
                    if (!direct) probe.bufferWait = probe.seeking - probe.pausedAt;
                    v.currentTime = probe.target;
                }""", mode == "direct")
                page.wait_for_function("probe.seek > 0", timeout=30_000)
                pixel(video, True)
                assert abs(video.evaluate("v => v.currentTime") - SEEK) < 0.15
                video.evaluate("v => v.play()")
                hear(video, 880)
                page.wait_for_function("v => v.ended", arg=video.element_handle(), timeout=60_000)
                probe = page.evaluate("probe")
                duration, dropped = video.evaluate("v => [v.duration, v.getVideoPlaybackQuality().droppedVideoFrames]")
                assert abs(duration - DURATION) < 0.2, duration
                if late_end:
                    assert final_buffer, "missing playlist reload after the last segment"
                    print(f"[ok] Late ENDLIST after {final_buffer[-1]:.3f} s of video ended at {duration:.3f} s")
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
        assert not probe["stalls"] and probe["frames"] + dropped > 24 * 14 and probe["frames"] > dropped, (probe, dropped)
        assert len(sessions) == len(requests) == 1
        assert 0 < probe["first"] and 0 < probe["seek"]
        return probe
    finally:
        browser.close()


# Follow the buffer on every frame. It runs lowest just before the second and third segments arrive.
OPENING = """rate => {
  const p = window.opening = {stalls: [], ahead: [], assets: []};
  document.querySelector('[data-testid="detail-play-btn"]').addEventListener('click',
    () => p.clicked = performance.now(), {capture: true, once: true});
  new PerformanceObserver(list => {
    for (const {name, startTime, responseEnd} of list.getEntries()) {
      if (name.includes('/native/')) p.assets.push([name.split('/').pop(), startTime, responseEnd]);
    }
  }).observe({type: 'resource'});
  document.addEventListener('loadedmetadata', ({target: v}) => {
    if (v.dataset?.testid !== 'prism-video-element' || p.video) return;
    p.video = v;
    v.playbackRate = rate;
    const sample = now => {
      p.first ??= now;
      const stall = p.stalls.at(-1);
      if (stall && !stall.length) stall.length = now - stall.began;
      p.ahead.push([v.currentTime, v.buffered.length ? v.buffered.end(0) - v.currentTime : 0]);
      v.requestVideoFrameCallback(sample);
    };
    v.requestVideoFrameCallback(sample);
    v.addEventListener('waiting', () => {
      if (p.first && !v.seeking) p.stalls.push({at: v.currentTime, began: performance.now(), length: 0});
    });
  }, true);
}"""


def opening(ctx, rate):
    """Start on a single four-second segment while the encoder is only 1.5 times real time."""
    browser, page, _ = new_viewer(ctx, f"opening-{rate}")

    def capabilities(route):
        body = route.request.post_data_json
        body["capabilities"].update(video_codecs=["vp9"], audio_codecs=["opus"], **MODES["full"][0])
        route.continue_(post_data=json.dumps(body))

    try:
        page.route("**/api/v1/playback/session", capabilities)
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").wait_for()
        page.evaluate(OPENING, rate)
        with page.expect_response("**/api/v1/playback/session") as opened:
            page.get_by_test_id("detail-play-btn").click()
        assert "adaptive VP9" in opened.value.json()["decision_reason"], opened.value.json()["decision_reason"]
        video = page.get_by_test_id(VIDEO)
        page.wait_for_function("v => v.currentTime > 13", arg=video.element_handle(), timeout=60_000)
        probe = page.evaluate("({video, ...rest}) => ({...rest, rate: video.playbackRate})", page.evaluate_handle("opening"))
        first = probe["first"]
        lowest, at = min((ahead, at) for at, ahead in probe["ahead"] if at < 12)
        lists = [(name, round(start - first), round(end - first)) for name, start, end in probe["assets"] if ".m3u8" in name]
        print(f"[opening {rate}x] first frame {first - probe['clicked']:.0f} ms, least buffered {lowest:.2f} s at {at:.2f} s, "
              f"stalls {[(round(s['at'], 2), round(s['length'])) for s in probe['stalls']]}, playlists {lists}")
        assert probe["rate"] == rate and len(probe["ahead"]) > 200, (probe["rate"], len(probe["ahead"]))
        assert not probe["stalls"] and lowest > 0.5, (probe["stalls"], lowest)
    finally:
        browser.close()


def reloads(ctx, item):
    """A player may ask for a segment that isn't there yet. The worker holds a few such requests, not for long."""
    api = ctx["api"]
    job = api("POST", "/api/v1/playback/session", {"item_id": item, "start_position_ms": 0, "capabilities": {
        "containers": ["webm"], "video_codecs": ["vp9"], "audio_codecs": ["opus"], "supports_s3_direct_decrypt": False,
        **MODES["full"][0],
    }})
    playlist = urljoin(job["native_hls_url"], "main.m3u8")

    def ask(query="?_HLS_msn=500", path=playlist):
        connection = HTTPConnection(urlsplit(ctx["base"]).netloc, timeout=30)
        connection.request("GET", path + query, headers={"Accept": "application/vnd.apple.mpegurl;reload=wait, */*"})
        return connection

    # Only hls.js says that it can wait. WebKit's own player must keep getting the playlist it can play.
    tag = b"#EXT-X-SERVER-CONTROL:CAN-BLOCK-RELOAD=YES"
    assert ask("").getresponse().read().splitlines().count(tag) == 1
    assert tag not in ask("", job["native_hls_url"]).getresponse().read(), "the master playlist never changes"
    assert tag not in api("GET", playlist, raw=True)[2]

    def answered(connections, seconds):
        return select.select([connection.sock for connection in connections], [], [], seconds)[0]

    held = [ask() for _ in range(4)]
    assert not answered(held, 1.5), "a request for a missing segment was not held"
    extra = ask()
    assert answered([extra], 4) and extra.getresponse().status == 200, "a fifth request was held"
    assert not answered(held, 0)
    for connection in (*held, extra):
        connection.close()
    # Closing them makes room at once, long before the worker would have answered.
    began = time.monotonic()
    waiting = ask()
    while answered([waiting], 1.5):
        waiting.close()
        assert time.monotonic() - began < 4, "closed connections still hold their places"
        waiting = ask()
    api("DELETE", f"/api/v1/transcode/{job['session_id']}")
    assert answered([waiting], 3), "stopping the conversion left a request waiting"
    assert waiting.getresponse().status == 404
    waiting.close()
    print("[ok] The worker held four playlist requests, let go of closed ones and answered the last when it was stopped")


def openings(ctx, item):
    ctx["api"]("PUT", "/api/v1/admin/settings/transcode", {
        "max_concurrent_transcodes": 2, "hls_segment_duration_secs": 4,
    })
    reloads(ctx, item)
    for rate in (1.25, 1):
        opening(ctx, rate)
    print("[ok] Films that start on one segment kept playing at 1.25x and 1x while the encoder caught up")


def exercise(ctx, item, *, paced=False):
    api = ctx["api"]
    ctx["metrics"] = api("PUT", "/api/v1/admin/settings/metrics", {"enabled": True})["token"]
    api("PUT", "/api/v1/admin/settings/transcode", {
        "max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2,
    })
    if paced:
        probe = compare(ctx, item, "full", *MODES["full"], late_end=True)
        assert probe["initialEnd"] < SEEK and probe["bufferWait"] > 0, probe
        print("[ok] The paced encoder filled the target after pause without a second session")
    else:
        for mode, (caps, reason) in MODES.items():
            compare(ctx, item, mode, caps, reason)


if __name__ == "__main__":
    run_movie_test(fixture, exercise)
    run_movie_test(fixture, lambda ctx, item: exercise(ctx, item, paced=True), pace_hls=True)
    run_movie_test(fixture, openings, pace_hls=True)
