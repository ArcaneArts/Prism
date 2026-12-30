"""Play films, conversions and music past the life of the access token, without starting over."""

import json
import os
import shutil
import signal
import subprocess
import time
from urllib.parse import urlsplit

from playwright.sync_api import expect

from player_ui import reveal_video_controls
from run_phase6_web_e2e import (
    ADMIN_PASSWORD, audio, go, listen_item, session_token, sign_in, start_worker, stop_worker, wait_until,
)
from run_phase7_audio_e2e import APPLE_HLS, FILM, VIDEO, hear, on_macos, run_media_test
from run_phase7_listen_e2e import attach_listen_meter
from run_phase7_mpv_e2e import BRIDGE, desktop, native_engine

TOKEN_TTL = 10  # The shortest the worker accepts.
DURATION = 70
OUTAGE_FILM = 180  # Longer than native HLS buffers and the worker is away.
SONGS = [("First Watch", 440, 34), ("Second Watch", 880, 12)]
RECORDING = ("Harbor Radio Log", 330, 900)  # Longer than a browser buffers ahead.
AUDIO = "prism-audio-element"
# Without Media Source the app hands HLS to the browser's own player, which reports less than hls.js.
NATIVE_HLS = "Object.defineProperty(window, 'MediaSource', {value: undefined}); delete window.ManagedMediaSource;"

# Browsers offer locks only on secure pages. Loopback counts as one, a worker's LAN address doesn't.
LAN_PAGE = "delete Navigator.prototype.locks;"

# Sample the clock often enough to notice a rewind, a reload or a pause for a new session.
PROBE = """media => {
    clearInterval(window.probe?.timer);
    const p = window.probe = {events: [], rewind: 0, stall: 0, src: media.currentSrc,
                              last: media.currentTime, moved: performance.now()};
    if (!media.probed) for (const name of ['emptied', 'loadstart', 'waiting', 'error', 'pause'])
        media.addEventListener(name, () => {
            const ranges = media.buffered;
            const ahead = ranges.length ? ranges.end(ranges.length - 1) - media.currentTime : 0;
            window.probe.events.push(`${name} at ${media.currentTime.toFixed(2)}s, ${ahead.toFixed(2)}s buffered`);
        });
    media.probed = true;
    p.timer = setInterval(() => {
        const now = performance.now(), at = media.currentTime;
        p.rewind = Math.max(p.rewind, p.last - at);
        if (at === p.last) p.stall = Math.max(p.stall, now - p.moved);
        else p.moved = now;
        p.last = at;
    }, 40);
}"""


def library(*, webkit, songs=SONGS, duration=DURATION):
    def make(media):
        folder = media / "Movies" / f"{FILM} (2024)"
        folder.mkdir(parents=True)
        codec = (["-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"] if webkit else
                 ["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1", "-c:a", "libopus"])
        # Enough data that the browser can't hold the whole film before the first token expires.
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
            f"testsrc2=size=854x480:rate=24:duration={duration},noise=alls=45:allf=t,format=yuv420p",
            "-f", "lavfi", "-i", f"sine=frequency=440:sample_rate=48000:duration={duration}",
            *codec, "-b:v", "14M", "-g", "48", str(folder / f"{folder.name}.{'mp4' if webkit else 'webm'}"),
        ], check=True)
        for number, (title, frequency, seconds) in enumerate(songs, 1):
            audio(media / "Music" / "Blue Shoal" / "Watches" / f"{number:02} {title}.mp3", seconds, frequency,
                  codec=("-c:a", "libmp3lame", "-b:a", "256k" if songs is SONGS else "96k"),
                  tags={"artist": "Blue Shoal", "album": "Watches", "title": title, "track": str(number)})

    return make


def prepare(api, songs=SONGS):
    def film():
        for movie in api("GET", "/api/v1/watch/home")["recent_movies"]:
            if movie["title"] == FILM and api("GET", f"/api/v1/items/{movie['id']}")["files"][0].get("audio_streams"):
                return movie["id"]

    item = wait_until(film, 60, "probed film")
    for title, _, _ in songs:
        wait_until(lambda: listen_item(api, "track", title), 40, title)
    return item


class Session:
    """Counts the access tokens, playback sessions and media requests of one signed-in page."""

    def __init__(self, page):
        self.page, self.tokens = page, [session_token(page)]
        self.opened, self.media, self.refused = [], [], []
        self.opened_at = []  # (seconds since this began, status, requested position)
        self.began = time.monotonic()
        self.fresh = None  # Media requests made by the time the first token had been replaced.
        page.on("response", self.record)

    def record(self, response):
        path = urlsplit(response.url).path
        # An expired token is refused once, refreshed and sent again.
        if path.endswith("/playback/session") and response.status != 401:
            self.opened.append(response)
            self.opened_at.append((round(time.monotonic() - self.began, 1), response.status,
                                   response.request.post_data_json.get("start_position_ms")))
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
        assert len(self.opened) == sessions, f"{len(self.opened)} playback sessions, expected {sessions}: {self.opened_at}"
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


def start_over(ctx, item):
    # Each scenario needs a full film. In particular a conversion resumed
    # past eight seconds would need a second session to seek back there.
    ctx["api"]("PUT", f"/api/v1/progress/{item}", {"position_ms": 0, "percent_complete": 0})


def watch(ctx, item, *, convert):
    start_over(ctx, item)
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
        if convert:
            # The paced encoder is only 1.5 times real time, so the first seconds can outrun it.
            # Look for interruptions once playback has a lead, still before the first refresh.
            page.wait_for_function("v => v.buffered.length && v.buffered.end(v.buffered.length - 1) - v.currentTime > 4",
                                   arg=video.element_handle(), timeout=20_000)
        video.evaluate(PROBE)
        started = video.evaluate("v => v.currentTime")
        session.outlive(2)
        at, stall = uninterrupted(video, page)
        # Two more refreshes are most of a token's lifetime apart. The app refreshes a little early.
        assert at - started > TOKEN_TTL * 0.8, (started, at)
        # Conversions keep fetching segments. A direct file needs a seek to make a new request.
        if convert:
            assert len(session.media) > session.fresh, "no segment was requested after the first token expired"
        before = len(session.media)
        target = 8 if convert else DURATION - 6
        if convert:
            buffered = video.evaluate("""v => Array.from({length: v.buffered.length},
                (_, i) => [v.buffered.start(i), v.buffered.end(i)])""")
            assert any(start <= target < end for start, end in buffered), (target, buffered, session.opened_at)
        video.evaluate("(v, target) => { v.currentTime = target; }", target)
        page.wait_for_function("([v, target]) => v.error || (!v.seeking && v.currentTime > target + 1)",
                               arg=[video.element_handle(), target], timeout=10_000)
        assert video.evaluate("v => v.error") is None
        # WebKit's media engine does not report its range requests.
        if ctx["browser"].browser_type.name == "chromium" and not convert:
            assert len(session.media) > before, "the seek needed no new request"
        session.clean(1)
        saved = ctx["api"]("GET", f"/api/v1/items/{job_item(session)}")["summary"]["progress"]
        assert saved and saved["position_ms"] > 5000, saved
        reveal_video_controls(page)
        page.get_by_test_id("close-player-btn").click()
        print(f"[ok] {'Converted' if convert else 'Direct'} film ran from {started:.1f}s to {at:.1f}s across "
              f"{len(session.tokens) - 1} token refreshes with one session (longest pause between clock samples "
              f"{stall:.0f} ms), then sought to {target}s")
    finally:
        browser.close()


def tabs(ctx, item, *, lan):
    """Two tabs share one login. The worker signs a device out if it uses a refresh token twice."""
    start_over(ctx, item)
    browser, first, _ = sign_in(ctx, "tabs", init_script=LAN_PAGE if lan else None)
    refreshes = []

    def record(response):
        if response.url.endswith("/api/v1/auth/refresh"):
            refreshes.append((response.request.post_data_json["refresh_token"], response.status))

    browser.on("response", record)
    try:
        assert first.evaluate("() => !navigator.locks") == lan
        second = browser.new_page()
        second.goto(ctx["base"])
        second.get_by_test_id("watch-tab").wait_for(state="attached", timeout=15_000)
        # Each player reports to the worker every five seconds, so both tabs need every new token.
        session = Session(first)
        film = open_film(first)
        go(second, "listen", "music")
        second.get_by_test_id("browse-tile-songs").click()
        second.get_by_test_id(f"track-row-{SONGS[0][0]}").get_by_role("button", name="Add to queue").click()
        song = second.get_by_test_id(AUDIO)
        second.wait_for_function("a => a.currentTime > 0.5 && !a.paused", arg=song.element_handle(), timeout=12_000)
        session.outlive(2)
        second.wait_for_timeout(6000)
        for page, media in ((first, film), (second, song)):
            assert not page.get_by_test_id("auth-username").count(), f"a tab was signed out: {[status for _, status in refreshes]}"
            assert media.evaluate("m => !m.paused && !m.error")
        assert len(refreshes) >= 2 and {status for _, status in refreshes} == {200}, [status for _, status in refreshes]
        assert len({token for token, _ in refreshes}) == len(refreshes), "a refresh token was used twice"
        kept = len(refreshes)
        reveal_video_controls(first)
        first.get_by_test_id("close-player-btn").click()
        go(second, "watch")
        second.get_by_test_id("profile-switcher-btn").click()
        second.get_by_test_id("sign-out-btn").click()
        for page in (second, first):
            page.get_by_test_id("auth-username").wait_for(timeout=10_000)
        first.get_by_test_id("auth-username").fill("admin")
        first.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
        first.get_by_test_id("auth-submit").click()
        for page in (first, second):
            page.get_by_test_id("desktop-sidebar").wait_for(state="attached", timeout=15_000)
        print(f"[ok] Two tabs {'on a plain LAN page ' if lan else ''}shared {kept} token refreshes while both played, "
              "then signed out and in together")
    finally:
        browser.close()


def expire_links(ctx):
    """What twelve hours do to the private links of open files."""
    pid = (ctx["worker_log"].parent / "worker" / "pgdata" / "postmaster.pid").read_text().splitlines()
    subprocess.run([shutil.which("psql"), "-X", "-q", "-h", "127.0.0.1", "-p", pid[3], "-U", "prism", "-d", "prism",
                    "-v", "ON_ERROR_STOP=1", "-c", "UPDATE file_links SET expires_at = NOW()"], check=True)


def outage(ctx):
    """Films and music carry on after their links expire and after the worker was away for a while."""
    webkit = ctx["browser"].browser_type.name == "webkit"

    def convert(route):
        body = route.request.post_data_json
        body["capabilities"].update(video_codecs=["vp9", "h264"], audio_codecs=["opus", "aac"], containers=["mkv"])
        route.continue_(post_data=json.dumps(body))

    def song(page):
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        page.get_by_test_id(f"track-row-{RECORDING[0]}").get_by_role("button", name="Add to queue").click()
        element = page.get_by_test_id(AUDIO)
        page.wait_for_function("a => a.currentTime > 1 && !a.paused", arg=element.element_handle(), timeout=20_000)
        return element

    ctx["api"]("PUT", "/api/v1/admin/settings/transcode", {
        **ctx["api"]("GET", "/api/v1/admin/settings/transcode"), "max_concurrent_transcodes": 4,
    })
    cases = [("film", open_film, False, None), ("song", song, False, None), ("conversion", open_film, True, None)]
    if webkit and on_macos("a conversion in WebKit's own player during an outage", APPLE_HLS):
        cases.append(("native conversion", open_film, True, NATIVE_HLS))
    browsers, opened, worker = [], [], None

    def goes_on(name, page, media, start, at, timeout):
        """Playback passes `at` in the element that is mounted now, without an error in between."""
        failure = page.get_by_role("alert")
        # An error screen takes the element away.
        wait_until(lambda: page.wait_for_timeout(100) or failure.count() or media.count() and media.evaluate(
            "(m, at) => !m.error && !m.paused && !m.seeking && m.currentTime > at", at - start(), timeout=5000), timeout,
            f"{name} to go on past {at:.1f}s", interval_s=0)
        assert not failure.count(), (name, failure.first.inner_text())
        # Reopening at the same spot repeats a moment at most. Starting over would be far below.
        position = start() + media.evaluate("m => m.currentTime")
        assert position < at + 15, (name, at, position)
        assert page.evaluate("window.ends") == 0, f"{name} reported a false end"

    try:
        for name, begin, converted, script in cases:
            browser, page, _ = sign_in(ctx, name, init_script=script)
            browsers.append(browser)
            page.evaluate("() => { window.ends = 0; document.addEventListener('ended', () => window.ends++, true); }")
            if converted:
                page.route("**/api/v1/playback/session", convert)
            session = Session(page)
            media = begin(page)
            native = script is not None
            start = lambda session=session, native=native: (session.opened[-1].json()["stream_start_ms"] / 1000 if native else 0)
            opened.append((name, page, session, media, start))
            if converted:
                # The film would be over before the worker stops.
                media.evaluate("m => m.pause()")
        files = [entry for entry in opened if entry[0] in ("film", "song")]
        for name, page, _, media, _ in files:
            page.wait_for_function("m => m.currentTime > 4", arg=media.element_handle(), timeout=15_000)
            media.evaluate("m => m.pause()") if name == "film" else page.get_by_test_id("mini-player-toggle").click()
            page.wait_for_function("m => m.paused", arg=media.element_handle())
        expire_links(ctx)
        for name, page, session, media, start in files:
            # Beyond what is buffered, unless WebKit already took the whole file with its first request.
            target = 40 if name == "film" else 600
            if name == "film":
                media.evaluate("(m, at) => { m.currentTime = at; void m.play().catch(() => {}); }", target)
            else:
                slider = page.get_by_test_id("mini-player").get_by_role("slider")
                box = slider.bounding_box()
                slider.click(position={"x": box["width"] * target / RECORDING[2], "y": box["height"] / 2})
                page.get_by_test_id("mini-player-toggle").click()
            goes_on(name, page, media, start, target + (1.5 if name == "film" else -10), 45)
            assert len(session.opened) == 2 or webkit and len(session.opened) == 1, (name, len(session.opened))
            print(f"[ok] The {name} went on near {target} s after its link had expired, "
                  f"{len(session.opened) - 1} reopened, {len(session.refused)} refused media reads")
            if name == "film":
                media.evaluate("m => m.pause()")
        for _, page, session, media, _ in opened:
            media.evaluate("m => { if (m.paused) void m.play().catch(() => {}); }")
            page.wait_for_function("m => m.currentTime > 4 && !m.paused", arg=media.element_handle(), timeout=15_000)
            session.refused.clear()
        before = {name: (start() + media.evaluate("m => m.currentTime"), len(session.opened))
                  for name, _, session, media, start in opened}
        # The worker also refuses the old links once it is back.
        expire_links(ctx)
        os.kill(ctx["worker_pid"], signal.SIGTERM)
        away = time.monotonic()
        root = ctx["worker_log"].parent
        wait_until(lambda: not (root / "worker" / "pgdata" / "postmaster.pid").exists(), 30, "worker to stop")
        while time.monotonic() - away < 45:
            for _, page, _, _, _ in opened:
                page.wait_for_timeout(100)
        for name, page, _, media, _ in opened:
            assert not page.get_by_role("alert").count() and media.count(), f"{name} gave up during the outage"
        stuck = {name: start() + media.evaluate("m => m.currentTime") for name, _, _, media, start in opened}
        assert max(stuck[name] for name in stuck if name != "song") < OUTAGE_FILM - 5, (stuck, "a film ended during the outage")
        worker, log, base = start_worker(ctx["worker_env"], root / "worker", root / "back.log", port=urlsplit(ctx["base"]).port)
        assert base == ctx["base"]
        for name, page, session, media, start in opened:
            goes_on(name, page, media, start, max(stuck[name], before[name][0]) + 1.5, 75)
            print(f"[ok] The {name} played on from {stuck[name]:.1f} s after 45 s without the worker, "
                  f"{len(session.opened) - before[name][1]} reopened")
    finally:
        for browser in browsers:
            browser.close()
        if worker is not None:
            stop_worker(worker, log)
            assert worker.returncode == 0, worker.returncode


def large_film(media):
    """Larger than the 150 MiB mpv reads ahead, and in a codec only mpv plays as it is."""
    folder = media / "Movies" / f"{FILM} (2024)"
    folder.mkdir(parents=True)
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=1280x720:rate=24:duration=90,noise=alls=80:allf=t,format=yuv420p",
        "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-shortest", "-c:a", "aac",
        "-c:v", "mpeg2video", "-b:v", "60M", "-maxrate", "60M", "-bufsize", "20M", "-g", "24", str(folder / f"{folder.name}.mkv"),
    ], check=True)


def mpv_outage(ctx, _item):
    """What outage() checks in the browser, for a file that libmpv reads."""
    loads, sent, worker = [], [], None

    def invoke(command):
        if command["command"] == "mpv_load":
            loads.append(command.get("startPositionMs") or 0)
        reply = send(command)
        if command["command"] != "events" or reply["events"]:
            sent.append((command["command"], reply))
        return reply

    with native_engine(ctx["base"]) as send:
        browser, page, _, _ = desktop(ctx, invoke)
        try:
            session = Session(page)
            page.get_by_test_id("detail-play-btn").click()
            stage, toggle = page.get_by_test_id("mpv-stage"), page.get_by_test_id("mpv-play-toggle")

            def position():
                return int(stage.get_attribute("data-position-ms", timeout=5000) or 0)

            def goes_on(at, timeout):
                modal = page.get_by_test_id("video-player-modal")
                failure = modal.get_by_role("alert")
                seen, until = [0], time.monotonic() + timeout
                while seen[-1] <= at and not failure.count():
                    assert time.monotonic() < until, (f"mpv to pass {at} ms", seen[-30:], loads, sent[-12:], modal.inner_text())
                    page.wait_for_timeout(100)
                    if stage.count():
                        seen.append(position())
                assert not failure.count(), failure.first.inner_text()
                assert toggle.get_attribute("aria-label") == "Pause" and seen[-1] < at + 15_000, (at, seen[-30:], loads)

            wait_until(lambda: position() > 3000, 20, "mpv playing")
            assert session.opened[-1].json()["delivery"] == "worker_stream"
            toggle.click()
            expire_links(ctx)
            seek = page.get_by_test_id("mpv-seek")
            box = seek.bounding_box()
            seek.click(position={"x": box["width"] * 30 / 90, "y": box["height"] / 2})
            toggle.click()
            goes_on(31_500, 45)
            assert len(loads) == 2 and 28_000 < loads[1] < 32_000, loads
            print(f"[ok] mpv went on at {loads[1]} ms after its link had expired")
            expire_links(ctx)
            os.kill(ctx["worker_pid"], signal.SIGTERM)
            away = time.monotonic()
            root = ctx["worker_log"].parent
            wait_until(lambda: not (root / "worker" / "pgdata" / "postmaster.pid").exists(), 30, "worker to stop")
            while time.monotonic() - away < 45:
                page.wait_for_timeout(200)
            stuck = position()
            worker, log, base = start_worker(ctx["worker_env"], root / "worker", root / "back.log", port=urlsplit(ctx["base"]).port)
            assert base == ctx["base"]
            goes_on(stuck + 1500, 75)
            assert len(loads) == 3 and abs(loads[2] - stuck) < 1500, (loads, stuck)
            page.get_by_test_id("close-player-btn").click()
            print(f"[ok] mpv played on from {stuck} ms after 45 s without the worker")
        finally:
            browser.close()
            if worker is not None:
                stop_worker(worker, log)
                assert worker.returncode == 0, worker.returncode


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
        # The next song may be open already. It plays in the page's other player.
        songs = [opened.request.post_data_json["item_id"] for opened in session.opened]
        assert len(songs) == len(set(songs)) <= 2, session.opened_at
        session.clean(len(songs))
        page.wait_for_function("""id => {
            const player = document.querySelector(`[data-testid="${id}"]`);
            return player.duration < 13 && player.currentTime > 1;
        }""", arg=AUDIO, timeout=20_000)
        hear(element, SONGS[1][1])
        session.clean(2)
        print(f"[ok] {SONGS[0][0]} played at {hz} Hz to {at:.1f}s across {len(session.tokens) - 1} token refreshes "
              f"(longest pause between clock samples {stall:.0f} ms), then the queue advanced")
    finally:
        browser.close()


def long_pause(ctx):
    """Pause conversions until the worker clears them, then press Play."""
    api, webkit = ctx["api"], ctx["browser"].browser_type.name == "webkit"
    settings = "/api/v1/admin/settings/transcode"
    original = api("GET", settings)
    api("PUT", settings, {**original, "max_concurrent_transcodes": 4, "idle_timeout_minutes": 1})
    scratch = ctx["worker_log"].parent / "worker" / "transcode"

    def convert(route):
        body = route.request.post_data_json
        body["capabilities"].update(video_codecs=["vp9", "h264"], audio_codecs=["aac" if webkit else "opus"],
                                    containers=["mkv"])
        route.continue_(post_data=json.dumps(body))

    def film(page):
        return open_film(page)

    def recording(page):
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        page.get_by_test_id(f"track-row-{RECORDING[0]}").get_by_role("button", name="Add to queue").click()
        element = page.get_by_test_id(AUDIO)
        page.wait_for_function("a => a.currentTime > 1 && !a.paused", arg=element.element_handle(), timeout=20_000)
        return element

    def pressed(page, name, media):
        if "recording" in name:
            page.get_by_test_id("mini-player-toggle").click()
        else:
            media.evaluate("m => m.paused ? void m.play() : m.pause()")

    cases = [("film", film, None), ("recording", recording, None)] + ([
        ("native film", film, NATIVE_HLS), ("native recording", recording, NATIVE_HLS),
    ] if webkit and on_macos("long pauses in WebKit's own player", APPLE_HLS) else [])
    opened, browsers = [], []
    try:
        for name, start, script in cases:
            browser, page, _ = sign_in(ctx, name, init_script=script)
            page.route("**/api/v1/playback/session", convert)
            session = Session(page)
            media = start(page)
            assert session.opened[-1].json()["delivery"] == "worker_hls", session.opened[-1].json()["decision_reason"]
            page.wait_for_function("m => m.currentTime > 3", arg=media.element_handle(), timeout=20_000)
            pressed(page, name, media)
            page.wait_for_function("m => m.paused", arg=media.element_handle())
            browsers.append(browser)
            opened.append((name, script, page, session, media, len(session.opened)))
        jobs = {name: scratch / session.opened[-1].json()["session_id"] for name, _, _, session, _, _ in opened}


        def converting():
            # Read the files, not the worker: a request would keep the conversion alive.
            playlists = [(name, path.read_bytes()) for name, job in jobs.items() for path in job.glob("*.m3u8")]
            return [name for name, text in playlists if b"#EXTINF" in text and b"#EXT-X-ENDLIST" not in text]

        # A player follows a playlist that is still growing, even while paused, and a busy host can
        # take minutes to convert the recording. Once it is finished nothing may keep it alive.
        began = time.monotonic()
        wait_until(lambda: not converting(), 600, "conversions to finish", 1)
        finished = time.monotonic()

        def alive():
            return [name for name, job in jobs.items() if job.exists()]

        try:
            wait_until(lambda: not alive(), 130, "paused conversions to expire", 1)
        except AssertionError:
            raise AssertionError(f"still open 130 s after converting: {alive()}") from None
        print(f"[pause] converted in {finished - began:.0f} s, expired {time.monotonic() - finished:.0f} s later")
        # Nobody is watching. A paused player must not start another conversion by itself.
        opened[0][2].wait_for_timeout(12_000)
        assert not [entry for entry in scratch.iterdir() if len(entry.name) == 36], "a paused player reopened"
        for name, script, page, session, media, before in opened:
            assert not page.get_by_role("alert").count() and len(session.opened) == before, name
            with page.expect_response(lambda r: r.url.endswith("/playback/session") and r.status != 401,
                                      timeout=45_000) as again:
                pressed(page, name, media)
            at = again.value.request.post_data_json["start_position_ms"]
            job = again.value.json()
            assert job["delivery"] == "worker_hls" and 2500 < at < 12_000, (name, at)
            media = page.get_by_test_id(AUDIO if "recording" in name else VIDEO)
            start = job["stream_start_ms"] / 1000 if script else 0
            page.wait_for_function("([m, at]) => m.error || (!m.paused && !m.seeking && m.currentTime > at + 1.5)",
                                   arg=[media.element_handle(), at / 1000 - start], timeout=20_000)
            assert media.evaluate("m => m.error?.code ?? null") is None
            expect(page.get_by_role("alert")).to_have_count(0)
            assert len(session.opened) == before + 1, name
            assert {status for status, _ in session.refused} <= {410}, session.refused
            print(f"[ok] Play after a long pause reopened the {name} at {at} ms without an error")
    finally:
        for browser in browsers:
            browser.close()
        api("PUT", settings, original)


def asleep(ctx, _item):
    """A laptop sleeps with a paused conversion. Waking up must not start another one, but Play must."""
    settings = "/api/v1/admin/settings/transcode"
    original = ctx["api"]("GET", settings)
    ctx["api"]("PUT", settings, {**original, "max_concurrent_transcodes": 4, "idle_timeout_minutes": 1})
    scratch = ctx["worker_log"].parent / "worker" / "transcode"

    def convert(route):
        body = route.request.post_data_json
        body["capabilities"].update(video_codecs=["vp9", "h264"], audio_codecs=["opus", "aac"], containers=["mkv"])
        route.continue_(post_data=json.dumps(body))

    browser, page, _ = sign_in(ctx, "asleep")
    try:
        page.route("**/api/v1/playback/session", convert)
        session = Session(page)
        video = open_film(page)
        video.evaluate("v => v.pause()")
        job = scratch / session.opened[-1].json()["session_id"]
        assert b"#EXT-X-ENDLIST" not in (job / "index.m3u8").read_bytes(), "the conversion was already finished"
        browser.set_offline(True)
        wait_until(lambda: page.wait_for_timeout(500) or not job.exists(), 130, "conversion to expire", interval_s=0)
        browser.set_offline(False)
        page.wait_for_timeout(25_000)
        assert len(session.opened) == 1, "waking up started a conversion"
        expect(page.get_by_role("alert")).to_have_count(0)
        at = video.evaluate("v => v.currentTime")
        video.evaluate("v => void v.play().catch(() => {})")
        wait_until(lambda: page.wait_for_timeout(100) or len(session.opened) == 2, 60, "a new conversion", interval_s=0)
        assert abs(session.opened[-1].request.post_data_json["start_position_ms"] / 1000 - at) < 1
        page.wait_for_function("([v, at]) => !v.paused && !v.seeking && v.currentTime > at + 1.5",
                               arg=[page.get_by_test_id(VIDEO).element_handle(), at], timeout=60_000)
        print(f"[ok] A conversion paused at {at:.1f} s stayed closed after a sleep and went on with Play")
    finally:
        browser.close()
        ctx["api"]("PUT", settings, original)


def libmpv(ctx, item):
    loads = []
    start_over(ctx, item)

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
            assert len(loads) == 1 and at - started > TOKEN_TTL * 1000, (len(loads), started, at)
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


def restart(ctx, item):
    """Films already open carry on through a quick worker restart: the file itself and conversions."""
    webkit = ctx["browser"].browser_type.name == "webkit"

    def convert(route):
        body = route.request.post_data_json
        body["capabilities"].update(video_codecs=["vp9", "h264"], audio_codecs=["opus", "aac"], containers=["mkv"])
        route.continue_(post_data=json.dumps(body))

    cases = [("direct film", False, None), ("conversion", True, None)]
    if webkit and on_macos("a conversion in WebKit's own player across a restart", APPLE_HLS):
        cases.append(("native conversion", True, NATIVE_HLS))
    ctx["api"]("PUT", "/api/v1/admin/settings/transcode", {
        **ctx["api"]("GET", "/api/v1/admin/settings/transcode"), "max_concurrent_transcodes": 4,
    })
    start_over(ctx, item)
    browsers, opened, worker = [], [], None
    try:
        for name, converted, script in cases:
            browser, page, _ = sign_in(ctx, name, init_script=script)
            browsers.append(browser)
            if converted:
                page.route("**/api/v1/playback/session", convert)
            session = Session(page)
            video = open_film(page)
            opened.append((name, page, session, video, len(session.opened)))
        for _, page, _, video, _ in opened:
            page.wait_for_function("v => v.currentTime > 4", arg=video.element_handle(), timeout=15_000)
            # Up Next and the queue listen on the element for the end of the file.
            video.evaluate("v => { window.ends = 0; v.addEventListener('ended', () => window.ends++); }")
        os.kill(ctx["worker_pid"], signal.SIGTERM)
        root = ctx["worker_log"].parent
        # The port closes first. PostgreSQL removes this file once it has shut down.
        wait_until(lambda: not (root / "worker" / "pgdata" / "postmaster.pid").exists(), 15, "worker to stop")
        worker, log, base = start_worker(ctx["worker_env"], root / "worker", root / "again.log",
                                         port=urlsplit(ctx["base"]).port)
        assert base == ctx["base"]
        for name, page, session, video, before in opened:
            if name == "direct film":
                target = DURATION - 8
                video.evaluate("(v, target) => { v.currentTime = target; }", target)
                page.wait_for_function("([v, target]) => v.error || (!v.seeking && !v.paused && v.currentTime > target + 2)",
                                       arg=[video.element_handle(), target], timeout=60_000)
                assert video.evaluate("v => v.error?.code ?? null") is None
                session.clean(before)
                print("[ok] An open film kept its session through a worker restart and sought to new data")
                continue
            # The conversion is gone. The native player only notices when its buffer runs out.
            failure = page.get_by_test_id("video-player-modal").get_by_role("alert")
            wait_until(lambda: page.wait_for_timeout(100) or len(session.opened) > before or failure.count(),
                       75, f"{name} to reopen", interval_s=0)
            assert not failure.count(), failure.first.inner_text()
            reopened = session.opened[-1]
            assert reopened.ok, reopened.status
            at = reopened.request.post_data_json["start_position_ms"] / 1000
            start = reopened.json()["stream_start_ms"] / 1000 if name == "native conversion" else 0
            page.wait_for_function("([v, at]) => v.error || (!v.paused && !v.seeking && v.currentTime > at + 1.5)",
                                   arg=[page.get_by_test_id(VIDEO).element_handle(), at - start], timeout=60_000)
            assert at > 4 and len(session.opened) == before + 1 and page.evaluate("window.ends") == 0, (name, at)
            expect(page.get_by_test_id("video-player-modal").get_by_role("alert")).to_have_count(0)
            assert {status for status, _ in session.refused} <= {401, 503}, session.refused
            print(f"[ok] The {name} reopened itself at {at:.1f}s after a worker restart, without a false ending")
    finally:
        for browser in browsers:
            browser.close()
        if worker is not None:
            stop_worker(worker, log)
            assert worker.returncode == 0, worker.returncode


def exercise(ctx, item):
    watch(ctx, item, convert=False)
    watch(ctx, item, convert=True)
    listen(ctx)
    for lan in (False, True):
        tabs(ctx, item, lan=lan)
    if ctx["browser"].browser_type.name == "chromium" and on_macos("mpv across token refreshes", BRIDGE):
        libmpv(ctx, item)
    restart(ctx, item)


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(library(webkit=webkit), prepare, lambda _, item: item, after_restart=exercise,
                       token_ttl=TOKEN_TTL, webkit=webkit, pace_hls=True)
        for check, length in ((long_pause, DURATION), (outage, OUTAGE_FILM)):
            run_media_test(library(webkit=webkit, songs=[RECORDING], duration=length), lambda api: prepare(api, [RECORDING]),
                           lambda _, item: item, after_restart=lambda ctx, _, check=check: check(ctx),
                           token_ttl=TOKEN_TTL, webkit=webkit)
        # Paced, so the film is still being converted when the laptop closes.
        run_media_test(library(webkit=webkit, songs=[], duration=OUTAGE_FILM), lambda api: prepare(api, []), asleep,
                       webkit=webkit, pace_hls=True)
    if on_macos("mpv during an outage", BRIDGE):
        run_media_test(large_film, lambda api: prepare(api, []), lambda _, item: item, after_restart=mpv_outage,
                       token_ttl=TOKEN_TTL)
