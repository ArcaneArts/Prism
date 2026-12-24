"""Play films, conversions and music past the life of the access token, without starting over."""

import json
import os
import signal
import socket
import subprocess
from urllib.parse import urlsplit

from playwright.sync_api import expect

from run_phase6_web_e2e import (
    audio, go, listen_item, session_token, sign_in, start_worker, stop_worker, wait_until,
)
from run_phase7_audio_e2e import FILM, VIDEO, hear, run_media_test
from run_phase7_listen_e2e import attach_listen_meter
from run_phase7_mpv_e2e import desktop, native_engine

TOKEN_TTL = 10  # The shortest the worker accepts.
DURATION = 70
SONGS = [("First Watch", 440, 34), ("Second Watch", 880, 12)]
AUDIO = "prism-audio-element"

# Sample the clock often enough to notice a rewind, a reload or a pause for a new session.
PROBE = """media => {
    clearInterval(window.probe?.timer);
    const p = window.probe = {events: [], rewind: 0, stall: 0, src: media.currentSrc,
                              last: media.currentTime, moved: performance.now()};
    if (!media.probed) for (const name of ['emptied', 'loadstart', 'waiting', 'error', 'pause'])
        media.addEventListener(name, () => window.probe.events.push(name));
    media.probed = true;
    p.timer = setInterval(() => {
        const now = performance.now(), at = media.currentTime;
        p.rewind = Math.max(p.rewind, p.last - at);
        if (at === p.last) p.stall = Math.max(p.stall, now - p.moved);
        else p.moved = now;
        p.last = at;
    }, 40);
}"""


def library(*, webkit):
    def make(media):
        folder = media / "Movies" / f"{FILM} (2024)"
        folder.mkdir(parents=True)
        codec = (["-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"] if webkit else
                 ["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1", "-c:a", "libopus"])
        # Enough data that the browser can't hold the whole film before the first token expires.
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
            f"testsrc2=size=854x480:rate=24:duration={DURATION},noise=alls=45:allf=t,format=yuv420p",
            "-f", "lavfi", "-i", f"sine=frequency=440:sample_rate=48000:duration={DURATION}",
            *codec, "-b:v", "14M", "-g", "48", str(folder / f"{folder.name}.{'mp4' if webkit else 'webm'}"),
        ], check=True)
        for number, (title, frequency, seconds) in enumerate(SONGS, 1):
            audio(media / "Music" / "Blue Shoal" / "Watches" / f"{number:02} {title}.mp3", seconds, frequency,
                  codec=("-c:a", "libmp3lame", "-b:a", "256k"),
                  tags={"artist": "Blue Shoal", "album": "Watches", "title": title, "track": str(number)})

    return make


def prepare(api):
    def film():
        for movie in api("GET", "/api/v1/watch/home")["recent_movies"]:
            if movie["title"] == FILM and api("GET", f"/api/v1/items/{movie['id']}")["files"][0].get("audio_streams"):
                return movie["id"]

    item = wait_until(film, 60, "probed film")
    for title, _, _ in SONGS:
        wait_until(lambda: listen_item(api, "track", title), 40, title)
    return item


class Session:
    """Counts the access tokens, playback sessions and media requests of one signed-in page."""

    def __init__(self, page):
        self.page, self.tokens = page, [session_token(page)]
        self.opened, self.media, self.refused = [], [], []
        self.fresh = None  # Media requests made by the time the first token had been replaced.
        page.on("response", self.record)

    def record(self, response):
        path = urlsplit(response.url).path
        if path.endswith("/playback/session"):
            self.opened.append(response)
        if response.request.method == "GET" and ("/api/v1/stream/" in path or "/api/v1/transcode/" in path):
            self.media.append(response.url)
            if response.status >= 400:
                self.refused.append((response.status, path))

    def outlive(self, tokens):
        """Keep playing until this many further tokens have replaced the one we started with."""
        goal = len(self.tokens) + tokens

        def rotated():
            self.page.wait_for_timeout(100)
            current = session_token(self.page)
            if current != self.tokens[-1]:
                self.tokens.append(current)
                self.fresh = self.fresh or len(self.media)
            return len(self.tokens) >= goal

        wait_until(rotated, tokens * (TOKEN_TTL + 8), f"{tokens} token refreshes", interval_s=0)
        self.page.wait_for_timeout(700)

    def clean(self, sessions):
        assert len(self.opened) == sessions, f"{len(self.opened)} playback sessions, expected {sessions}"
        assert not self.refused, self.refused
        assert not any(token in url for url in self.media for token in self.tokens), "a media URL carried the account token"


def uninterrupted(media, page):
    # Keep media URLs out of failure messages. Before the fix they carried the account token.
    probe = page.evaluate("({events: probe.events, rewind: probe.rewind, stall: probe.stall})")
    at, paused, failed, same = media.evaluate("m => [m.currentTime, m.paused, m.error?.code ?? null, m.currentSrc === probe.src]")
    assert not probe["events"] and probe["rewind"] == 0 and probe["stall"] < 1000, probe
    assert not paused and failed is None and same, (at, paused, failed, same)
    return at, probe["stall"]


def open_film(page):
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id(VIDEO)
    video.wait_for()
    page.wait_for_function("v => v.currentTime > 1 && !v.paused", arg=video.element_handle(), timeout=20_000)
    return video


def watch(ctx, *, convert):
    browser, page, _ = sign_in(ctx, "convert" if convert else "direct")
    if convert:
        def remux(route):
            body = route.request.post_data_json
            body["capabilities"].update(video_codecs=["vp9", "h264"], audio_codecs=["opus", "aac"], containers=["mkv"])
            route.continue_(post_data=json.dumps(body))

        page.route("**/api/v1/playback/session", remux)
    try:
        session = Session(page)
        video = open_film(page)
        job = session.opened[-1].json()
        assert job["delivery"] == ("worker_hls" if convert else "worker_stream"), job["decision_reason"]
        opened = len(session.opened)
        video.evaluate(PROBE)
        started = video.evaluate("v => v.currentTime")
        session.outlive(2)
        at, stall = uninterrupted(video, page)
        assert at - started > TOKEN_TTL * 2 - 2, (started, at)
        # Conversions keep fetching segments. A direct file needs a seek to make a new request.
        if convert:
            assert len(session.media) > session.fresh, "no segment was requested after the first token expired"
        before = len(session.media)
        target = 8 if convert else DURATION - 6
        video.evaluate("(v, target) => { v.currentTime = target; }", target)
        page.wait_for_function("([v, target]) => v.error || (!v.seeking && v.currentTime > target + 1)",
                               arg=[video.element_handle(), target], timeout=10_000)
        assert video.evaluate("v => v.error") is None
        # WebKit's media engine does not report its range requests.
        if ctx["browser"].browser_type.name == "chromium" and not convert:
            assert len(session.media) > before, "the seek needed no new request"
        session.clean(opened)
        saved = ctx["api"]("GET", f"/api/v1/items/{job_item(session)}")["summary"]["progress"]
        assert saved and saved["position_ms"] > 5000, saved
        page.get_by_test_id("close-player-btn").click()
        print(f"[ok] {'Converted' if convert else 'Direct'} film ran from {started:.1f}s to {at:.1f}s across "
              f"{len(session.tokens) - 1} token refreshes with one session (longest pause between clock samples "
              f"{stall:.0f} ms), then sought to {target}s")
    finally:
        browser.close()


def job_item(session):
    return session.opened[-1].request.post_data_json["item_id"]


def listen(ctx):
    browser, page, _ = sign_in(ctx, "listen-long")
    try:
        attach_listen_meter(page)
        session = Session(page)
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        for title, _, _ in SONGS:
            page.get_by_test_id(f"track-row-{title}").get_by_role("button", name="Add to queue").click()
        element = page.get_by_test_id(AUDIO)
        page.wait_for_function("a => a.currentTime > 0.5 && !a.paused", arg=element.element_handle(), timeout=12_000)
        element.evaluate(PROBE)
        session.outlive(2)
        at, stall = uninterrupted(element, page)
        # WebKit is kept muted and stops feeding the meter after about four seconds. A seek
        # wakes it. It comes after the check above, so it can't hide an interruption.
        element.evaluate("a => { a.currentTime -= 1; }")
        hz = hear(element, SONGS[0][1])
        session.clean(1)
        # The queue moves on with a link opened by the current token.
        page.wait_for_function("a => a.duration < 13 && a.currentTime > 1", arg=element.element_handle(), timeout=20_000)
        hear(element, SONGS[1][1])
        session.clean(2)
        print(f"[ok] {SONGS[0][0]} played at {hz} Hz to {at:.1f}s across {len(session.tokens) - 1} token refreshes "
              f"(longest pause between clock samples {stall:.0f} ms), then the queue advanced")
    finally:
        browser.close()


def libmpv(ctx):
    loads = []

    def invoke(command):
        if command["command"] == "mpv_load":
            loads.append(command["url"])
        return send(command)

    with native_engine(ctx["base"]) as send:
        browser, page, _, _ = desktop(ctx, invoke)
        try:
            session = Session(page)
            page.get_by_test_id("detail-play-btn").click()
            stage = page.get_by_test_id("mpv-stage")

            def position():
                return int(stage.get_attribute("data-position-ms", timeout=2000) or 0)

            wait_until(lambda: position() > 1000, 12, "mpv playing")
            started = position()
            session.outlive(2)
            at = position()
            assert len(loads) == 1 and at - started > (TOKEN_TTL * 2 - 2) * 1000, (len(loads), started, at)
            assert not any(token in loads[0] for token in session.tokens)
            status = page.request.get(loads[0], headers={"Range": "bytes=0-15"}).status
            assert status == 206, status
            session.clean(1)
            page.get_by_test_id("mpv-seek").press("Shift+ArrowLeft")
            wait_until(lambda: position() < at - 5000, 5, "mpv rewind")
            expect(page.get_by_test_id("mpv-play-toggle")).to_have_attribute("aria-label", "Pause")
            page.get_by_test_id("close-player-btn").click()
            print(f"[ok] libmpv ran from {started} ms to {at} ms across {len(session.tokens) - 1} token refreshes on one load")
        finally:
            browser.close()


def restart(ctx):
    """A film already open carries on through a quick worker restart, seeks included."""
    browser, page, _ = sign_in(ctx, "restart")
    worker = None
    try:
        session = Session(page)
        video = open_film(page)
        page.wait_for_function("v => v.currentTime > 4", arg=video.element_handle(), timeout=15_000)
        video.evaluate(PROBE)
        os.kill(ctx["worker_pid"], signal.SIGTERM)
        wait_until(lambda: not listening(ctx["base"]), 10, "worker to stop")
        root = ctx["worker_log"].parent
        worker, log, base = start_worker(ctx["worker_env"], root / "worker", root / "again.log",
                                         port=urlsplit(ctx["base"]).port)
        assert base == ctx["base"]
        video.evaluate("(v, target) => { v.currentTime = target; }", DURATION - 8)
        page.wait_for_function("([v, target]) => v.error || (!v.seeking && !v.paused && v.currentTime > target + 2)",
                               arg=[video.element_handle(), DURATION - 8], timeout=20_000)
        assert video.evaluate("v => v.error?.code ?? null") is None
        expect(page.get_by_role("button", name="Retry playback")).to_have_count(0)
        session.clean(1)
        print("[ok] An open film kept its session through a worker restart and sought to new data")
    finally:
        browser.close()
        if worker is not None:
            stop_worker(worker, log)
            assert worker.returncode == 0, worker.returncode


def listening(base):
    with socket.socket() as probe:
        probe.settimeout(1)
        return probe.connect_ex(("127.0.0.1", urlsplit(base).port)) == 0


def exercise(ctx, _item):
    watch(ctx, convert=False)
    watch(ctx, convert=True)
    listen(ctx)
    if ctx["browser"].browser_type.name == "chromium":
        libmpv(ctx)
    restart(ctx)


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(library(webkit=webkit), prepare, lambda _, item: item, after_restart=exercise,
                       token_ttl=TOKEN_TTL, webkit=webkit, pace_hls=True)
