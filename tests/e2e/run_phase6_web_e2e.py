#!/usr/bin/env python3
"""Headless Playwright E2E for Prism Phase 6.

One live prism-worker (embedded web UI, temp data dir, every online catalog pointed nowhere) and
headless Chromium; Docker MinIO starts only for the sections that need S3. Each section is a
function; `PRISM_P6_ONLY=live_sync` runs a subset while iterating, and `PRISM_P6_SHOTS=<dir>` saves
screenshots for review.

  * live_sync: three browsers signed in as the admin, two on the main profile and one on a kids
    profile, sit on Watch home. Progress made in the first appears on the second's Continue
    watching within seconds, without a reload, carried by the event socket; the kids profile's
    page never gets it. Finishing the episode in the first takes it off the second's shelf.
  * offline_replay: the video player keeps saving progress while the browser is offline; the
    writes wait in local storage with the time they were made and reach the worker once it's back
    online, without a reload.
  * episode_names: a file holding two episodes (`Starbound.S01E03-E04.Double.Feature.webm`, no
    NFO, in the show's `{tmdb-…}` folder) is filed as both episodes of the season; each plays from
    the same file.
  * extras_missing: against a small mock TVmaze served by this script, a show with episodes 1 and
    3 lists the aired episode 2 as missing on its page (not episode 4, which airs later), and the
    list can be hidden; the show's featurette and a film's trailer show in their Extras rows and
    play.
  * listen_metadata: against a mock Audnexus, iTunes directory and LRCLIB served by this script,
    an audiobook named with its ASIN gets its narrator, series, chapters and cover (shown on its
    page), a podcast episode its show's directory name and artwork with the number out of its
    title, and a tagged song synced lyrics, shown in Now Playing with where they came from.

The web UI is served from the worker's embedded dist: rebuild apps/web first.
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from playwright.sync_api import sync_playwright  # noqa: E402

from run_phase2_web_e2e import pick_free_port  # noqa: E402
from run_phase4_web_e2e import Api, go, wait_until  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
ADMIN_PASSWORD = "prism-p6-pass-123"
SHOW = "Starbound"


def webm(path: Path, seconds: int, freq: int):
    """A small VP9/Opus WebM (Playwright's Chromium has no H.264)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([
        "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", f"testsrc=duration={seconds}:size=320x180:rate=24",
        "-f", "lavfi", "-i", f"sine=frequency={freq}:duration={seconds}",
        "-c:v", "libvpx-vp9", "-b:v", "200k", "-deadline", "realtime", "-cpu-used", "8",
        "-c:a", "libopus", "-b:a", "48k", str(path),
    ], check=True)


def make_media(media_dir: Path):
    # Two episodes with NFO sidecars, so they're identified with every catalog offline.
    show_root = media_dir / "TV" / f"{SHOW} (2024) {{tmdb-77709}}"
    season = show_root / "Season 01"
    season.mkdir(parents=True, exist_ok=True)
    (show_root / "tvshow.nfo").write_text(f"<tvshow><title>{SHOW}</title><tmdbid>77709</tmdbid></tvshow>")
    for n, title, freq in ((1, "Pilot", 380), (2, "Orbit", 460)):
        stem = f"{SHOW} - S01E0{n} - {title}"
        webm(season / f"{stem}.webm", 4, freq)
        (season / f"{stem}.nfo").write_text(
            f"<episodedetails><title>{title}</title><season>1</season><episode>{n}</episode>"
            f"<tmdbid>77709</tmdbid></episodedetails>")
    # One file, two episodes, named the scene way and without an NFO.
    webm(season / f"{SHOW}.S01E03-E04.Double.Feature.webm", 6, 540)
    # A show the mock TVmaze knows, missing its (aired) episode 2, with a featurette; a film filed
    # by name with its trailer.
    comet = media_dir / "TV" / MOCK_SHOW["name"]
    webm(comet / "Season 01" / "Comet.Watch.S01E01.webm", 4, 300)
    webm(comet / "Season 01" / "Comet.Watch.S01E03.webm", 4, 320)
    webm(comet / "Featurettes" / "Inside Comet Watch.webm", 4, 340)
    film = media_dir / "Movies" / "Lumen (2023)"
    webm(film / "Lumen (2023).webm", 5, 360)
    webm(film / "Lumen (2023)-trailer.webm", 4, 380)
    # Listen: an audiobook named with its ASIN, a podcast episode, a tagged song with no lyrics.
    audio(media_dir / "Audiobooks" / f"{BOOK['author']} - {BOOK['title']} [{BOOK['asin']}].m4b",
          120, 220, codec=["-c:a", "aac", "-b:a", "24k", "-f", "mp4"])
    audio(media_dir / "Podcasts" / "Night Signals" / "Episode 12 - The Long Wave.mp3", 6, 250)
    audio(media_dir / "Music" / "Lumen Choir" / "Daybreak" / "01 First Light.mp3", 8, 270,
          tags={"artist": "Lumen Choir", "title": "First Light", "album": "Daybreak", "track": "1"})


def audio(path: Path, seconds: int, freq: int, codec=("-c:a", "libmp3lame", "-b:a", "64k"), tags=None):
    """A sine tone with exactly `tags`."""
    path.parent.mkdir(parents=True, exist_ok=True)
    meta = [arg for k, v in (tags or {}).items() for arg in ("-metadata", f"{k}={v}")]
    subprocess.run([
        "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", f"sine=frequency={freq}:duration={seconds}", "-map_metadata", "-1",
        *meta, *codec, str(path),
    ], check=True)


# What the mock Audnexus knows about the one audiobook, and LRCLIB about the one song.
BOOK = {"asin": "B0GLASS001", "title": "The Glass Orbit", "author": "Mara Quill", "narrator": "Theo Lark",
        "series": "Orbit Cycle"}
SHOW_NAME = "The Night Signals Podcast"
LYRICS = "[00:00.50]Morning breaks the glass\n[00:03.00]We sing the first light in\n"


def cover_png() -> bytes:
    """A 400×400 test pattern, so the screenshots show that the artwork was applied."""
    return subprocess.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "testsrc2=size=400x400:rate=1", "-frames:v", "1",
        "-f", "image2pipe", "-c:v", "png", "-",
    ], check=True, capture_output=True).stdout


PNG = cover_png()


# The one show the mock TVmaze knows: episode 4 airs in the future.
MOCK_SHOW = {
    "id": 501, "name": "Comet Watch", "premiered": "2018-02-01",
    "episodes": [(1, 1, "First Light", "2018-02-01"), (1, 2, "Perihelion", "2018-02-08"),
                 (1, 3, "Tail", "2018-02-15"), (1, 4, "Return", "2099-01-01")],
}


class TvMazeMock(BaseHTTPRequestHandler):
    """Just enough of TVmaze for one show: search, the show, its episodes."""

    def _json(self, body, status=200):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    @staticmethod
    def _show():
        return {"id": MOCK_SHOW["id"], "name": MOCK_SHOW["name"], "premiered": MOCK_SHOW["premiered"],
                "summary": "", "status": "Ended", "genres": [], "rating": {"average": 8.0}, "image": None,
                "network": {"name": "Net", "country": {"code": "US"}}}

    @staticmethod
    def _episode(season, number, name, airdate):
        return {"id": MOCK_SHOW["id"] * 1000 + season * 100 + number, "name": name, "season": season,
                "number": number, "airdate": airdate, "runtime": 1, "summary": "", "image": None}

    def do_GET(self):  # noqa: N802
        url = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(url.query).items()}
        parts = [p for p in url.path.split("/") if p]
        known = str(MOCK_SHOW["id"])
        if parts == ["search", "shows"]:
            words = q.get("q", "").lower().split()
            hit = bool(words) and all(w in MOCK_SHOW["name"].lower().split() for w in words)
            return self._json([{"score": 1.0, "show": self._show()}] if hit else [])
        if len(parts) >= 2 and parts[0] == "shows" and parts[1] == known:
            rest = parts[2:]
            if not rest:
                return self._json(self._show())
            if rest in (["images"], ["akas"]):
                return self._json([])
            if rest == ["episodes"]:
                return self._json([self._episode(*e) for e in MOCK_SHOW["episodes"]])
            if rest == ["episodebynumber"]:
                key = (int(q.get("season", 0)), int(q.get("number", 0)))
                found = next((e for e in MOCK_SHOW["episodes"] if (e[0], e[1]) == key), None)
                return self._json(self._episode(*found) if found else {}, 200 if found else 404)
        return self._json({}, 404)

    def log_message(self, *_):
        pass


class ListenMock(BaseHTTPRequestHandler):
    """Audnexus, the iTunes directory and LRCLIB for the listen_metadata section."""

    def _json(self, body, status=200):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):  # noqa: N802
        url = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(url.query).items()}
        base = f"http://127.0.0.1:{self.server.server_address[1]}"
        if url.path == f"/audnexus/books/{BOOK['asin']}":
            return self._json({
                "asin": BOOK["asin"], "title": BOOK["title"], "authors": [{"name": BOOK["author"]}],
                "narrators": [{"name": BOOK["narrator"]}], "releaseDate": "2022-03-01T00:00:00.000Z",
                "summary": "<p>A ring of glass around a dying star.</p>", "image": f"{base}/art/book.png",
                "seriesPrimary": {"name": BOOK["series"], "position": "1"},
            })
        if url.path == f"/audnexus/books/{BOOK['asin']}/chapters":
            return self._json({"asin": BOOK["asin"], "isAccurate": True, "runtimeLengthMs": 120_000, "chapters": [
                {"title": "Opening Credits", "startOffsetMs": 0, "lengthMs": 15_000},
                {"title": "The Ring", "startOffsetMs": 15_000, "lengthMs": 55_000},
                {"title": "The Star", "startOffsetMs": 70_000, "lengthMs": 50_000},
            ]})
        if url.path == "/itunes/search":
            if q.get("media") != "podcast":
                return self._json({"resultCount": 0, "results": []})
            return self._json({"resultCount": 1, "results": [{
                "collectionId": 9001, "collectionName": SHOW_NAME, "artistName": "Night Signals Media",
                "artworkUrl600": f"{base}/art/show.png", "primaryGenreName": "Science"}]})
        if url.path == "/lrclib/api/get" and q.get("track_name") == "First Light":
            return self._json({"trackName": "First Light", "artistName": "Lumen Choir", "duration": 8.0,
                               "instrumental": False, "plainLyrics": None, "syncedLyrics": LYRICS})
        if url.path == "/lrclib/api/search":
            return self._json([])
        if url.path.startswith("/art/"):
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(PNG)))
            self.end_headers()
            self.wfile.write(PNG)
            return None
        return self._json({}, 404)

    def log_message(self, *_):
        pass


def start_listen_mock():
    server = ThreadingHTTPServer(("127.0.0.1", 0), ListenMock)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def start_tvmaze_mock():
    server = ThreadingHTTPServer(("127.0.0.1", 0), TvMazeMock)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def shot(page, name, reveal=None, phone=True):
    """Light and dark screenshots at desktop (and phone) width when PRISM_P6_SHOTS is set."""
    out = os.environ.get("PRISM_P6_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    size = page.viewport_size
    devices = [("desktop", size)] + ([("phone", {"width": 390, "height": 844})] if phone else [])
    for device, viewport in devices:
        page.set_viewport_size(viewport)
        if reveal is not None:
            reveal.scroll_into_view_if_needed()
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(400)
            page.screenshot(path=str(Path(out) / f"p6-{device}-{name}-{scheme}.png"))
    page.set_viewport_size(size)
    page.emulate_media(color_scheme="light")
    page.wait_for_timeout(300)


def sign_in(ctx, label, username="admin", password=ADMIN_PASSWORD):
    """A fresh browser context signed in through the auth screen; returns (context, page, token)."""
    bctx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900})
    page = bctx.new_page()
    page.on("console", lambda m: print(f"[{label}:{m.type}] {m.text}") if m.type == "error" else None)
    page.on("pageerror", lambda e: ctx["page_errors"].append(f"{label}: {e}"))
    page.goto(ctx["base"], wait_until="networkidle")
    page.get_by_test_id("auth-username").fill(username)
    page.get_by_test_id("auth-password").fill(password)
    page.get_by_test_id("auth-submit").click()
    page.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    return bctx, page, session_token(page)


def session_token(page) -> str:
    return page.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1')).accessToken")


def episodes_of(api, show_title):
    """The show's episodes once the scan and offline identification have filed them."""
    show = wait_until(
        lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_series"] if x["title"] == show_title), None),
        60, f"{show_title} series")
    seasons = wait_until(lambda: api("GET", f"/api/v1/items/{show['id']}/children"), 30, f"{show_title} seasons")
    return wait_until(
        lambda: (lambda e: e if len(e) >= 2 else None)(api("GET", f"/api/v1/items/{seasons[0]['id']}/children")),
        30, f"{show_title} episodes")


def put_progress_from(page, item_id, position_ms, percent, completed=None):
    """Progress written by this browser's session, as its player would."""
    page.evaluate(
        """async ([id, pos, pct, done]) => {
            const token = JSON.parse(localStorage.getItem('prism_session_v1')).accessToken;
            const res = await fetch(`/api/v1/progress/${id}`, {
              method: 'PUT',
              headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
              body: JSON.stringify({ position_ms: pos, percent_complete: pct, playback_rate: null,
                                     completed: done, selected_audio_stream: null, selected_subtitle_stream: null }),
            });
            if (!res.ok) throw new Error(`progress ${res.status}`);
        }""",
        [item_id, position_ms, percent, completed],
    )


# ---- Sections ----------------------------------------------------------------------------------


def section_live_sync(ctx):
    api = ctx["api"]
    pilot = next(e for e in episodes_of(api, SHOW) if e["title"] == "Pilot")
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": None, "pin": None,
    })

    phone_ctx, phone, _ = sign_in(ctx, "phone")
    tv_ctx, tv, _ = sign_in(ctx, "tv")
    kid_ctx, kid, kid_token = sign_in(ctx, "kid")
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None}, token=kid_token)
    kid.reload(wait_until="networkidle")
    kid.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    for page in (tv, kid):
        assert page.get_by_test_id("watch-continue").count() == 0, "nothing is in progress yet"
    tv.wait_for_timeout(1500)  # sockets open

    # Progress made on the phone reaches the TV's Continue watching without a reload.
    started = time.time()
    put_progress_from(phone, pilot["id"], 1500, 0.4)
    tv.get_by_test_id("watch-continue").get_by_test_id("media-card-Pilot").wait_for(timeout=10_000)
    print(f"  Continue watching updated on the second browser in {time.time() - started:.1f}s")
    shot(tv, "live-continue-watching", reveal=tv.get_by_test_id("watch-continue"))

    # The kids profile's page hears nothing about the main profile's progress.
    kid.wait_for_timeout(3000)
    assert kid.get_by_test_id("watch-continue").count() == 0, "the kids profile got the main profile's progress"

    # Finishing it on the phone takes it off the TV's shelf, again without a reload.
    put_progress_from(phone, pilot["id"], 4000, 1.0, completed=True)
    tv.locator('[data-testid=watch-continue] [data-testid="media-card-Pilot"]').wait_for(
        state="detached", timeout=10_000)
    print("  finished on the phone, gone from the TV's Continue watching")

    for c in (phone_ctx, tv_ctx, kid_ctx):
        c.close()


def section_offline_replay(ctx):
    api = ctx["api"]
    orbit = next(e for e in episodes_of(api, SHOW) if e["title"] == "Orbit")
    bctx, page, _ = sign_in(ctx, "offline")
    show = next(x for x in api("GET", "/api/v1/watch/home")["recent_series"] if x["title"] == SHOW)
    go(page, "watch", "shows")
    page.get_by_test_id(f"media-card-{show['title']}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    page.get_by_test_id("play-episode-S01E02").click()
    page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    video = page.get_by_test_id("prism-video-element")
    page.wait_for_function(
        "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && v.duration > 0; }",
        timeout=15_000,
    )
    progress = lambda: (api("GET", f"/api/v1/items/{orbit['id']}")["summary"].get("progress") or {})

    # Online: the player's write lands as usual.
    video.evaluate("v => { v.pause(); v.currentTime = 1.0; }")
    wait_until(lambda: progress().get("position_ms") == 1000, 15, "the online write")

    # Offline: the next writes stay in the browser with their time.
    bctx.set_offline(True)
    went_offline = time.time()
    video.evaluate("v => { v.currentTime = 3.0; }")
    queued = wait_until(
        lambda: (lambda q: q if q and q[0]["req"]["position_ms"] == 3000 else None)(
            page.evaluate("() => JSON.parse(localStorage.getItem('prism_progress_queue_v1') || '[]')")),
        15, "a queued write")
    assert len(queued) == 1 and queued[0]["itemId"] == orbit["id"], queued
    stamp = queued[0]["req"]["client_updated_at"]
    assert progress().get("position_ms") == 1000, "nothing reached the worker while offline"
    print(f"  queued offline: {queued[0]['req']['position_ms']} ms at {stamp}")

    # Back online: the queue goes out without a reload and keeps its device time.
    page.wait_for_timeout(max(0, 2000 - int((time.time() - went_offline) * 1000)))
    bctx.set_offline(False)
    kept = wait_until(lambda: (lambda p: p if p.get("position_ms") == 3000 else None)(progress()), 15, "the replayed write")
    assert kept["client_updated_at"].startswith(stamp[:19]), (kept["client_updated_at"], stamp)
    wait_until(lambda: page.evaluate("() => localStorage.getItem('prism_progress_queue_v1') === null"), 10, "an empty queue")
    print("  replayed on reconnect with the time it was made offline")
    page.get_by_test_id("close-player-btn").click()
    bctx.close()


def section_episode_names(ctx):
    api = ctx["api"]
    episodes = wait_until(
        lambda: (lambda e: e if len(e) >= 4 else None)(episodes_of(api, SHOW)), 60, "four episodes")
    numbers = sorted(e["episode_number"] for e in episodes)
    assert numbers == [1, 2, 3, 4], numbers
    double = [e for e in episodes if e["episode_number"] in (3, 4)]
    files = {
        e["episode_number"]: [f["source_object_id"] for f in api("GET", f"/api/v1/items/{e['id']}")["files"]]
        for e in double
    }
    assert files[3] == files[4] and len(files[3]) == 1, files
    print(f"  S01E03 and S01E04 share one file: {files[3][0]}")

    bctx, page, _ = sign_in(ctx, "episodes")
    go(page, "watch", "shows")
    page.get_by_test_id(f"media-card-{SHOW}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    for code in ("S01E03", "S01E04"):
        page.get_by_test_id(f"play-episode-{code}").wait_for(timeout=10_000)
    shot(page, "multi-episode-season", reveal=page.get_by_test_id("play-episode-S01E04"))
    page.get_by_test_id("play-episode-S01E04").click()
    page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    page.wait_for_function(
        "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && v.duration > 5; }",
        timeout=15_000,
    )
    print("  S01E04 plays the six-second double file")
    page.get_by_test_id("close-player-btn").click()
    bctx.close()


def section_extras_missing(ctx):
    api = ctx["api"]
    show = wait_until(
        lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_series"] if x["title"] == MOCK_SHOW["name"]), None),
        60, "the mock TVmaze show")
    want = [{"season_number": 1, "episode_number": 2, "title": "Perihelion", "air_date": "2018-02-08"}]
    wait_until(lambda: api("GET", f"/api/v1/items/{show['id']}/missing-episodes") == want, 30, "episode 2 missing")
    extras = wait_until(lambda: api("GET", f"/api/v1/items/{show['id']}")["extras"] or None, 30, "the show's extra")
    assert [(x["title"], x["subtitle"]) for x in extras] == [("Inside Comet Watch", "Featurette")], extras
    film = wait_until(
        lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == "Lumen"), None),
        60, "the film")
    film_extras = wait_until(lambda: api("GET", f"/api/v1/items/{film['id']}")["extras"] or None, 30, "the film's trailer")
    assert [(x["title"], x["subtitle"]) for x in film_extras] == [("Trailer", "Trailer")], film_extras
    print("  episode 2 is missing (4 hasn't aired); the featurette and trailer are extras")

    bctx, page, _ = sign_in(ctx, "extras")
    go(page, "watch", "shows")
    page.get_by_test_id(f"media-card-{MOCK_SHOW['name']}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    page.get_by_test_id("missing-episode-S01E02").wait_for(timeout=10_000)
    assert page.get_by_test_id("missing-episode-S01E04").count() == 0
    # In order: 1, missing 2, 3.
    order = page.eval_on_selector_all(
        "[data-testid^='play-episode-'], [data-testid^='missing-episode-']",
        "els => els.map(e => e.dataset.testid)")
    assert order == ["play-episode-S01E01", "missing-episode-S01E02", "play-episode-S01E03"], order
    page.get_by_test_id("title-extras").wait_for(timeout=10_000)
    shot(page, "show-missing-and-extras", reveal=page.get_by_test_id("missing-episode-S01E02"))
    page.get_by_test_id("toggle-missing-episodes").click()
    page.get_by_test_id("missing-episode-S01E02").wait_for(state="detached", timeout=5_000)
    page.get_by_test_id("toggle-missing-episodes").click()
    page.get_by_test_id("missing-episode-S01E02").wait_for(timeout=5_000)
    print("  the show page lists episode 2 as missing, between 1 and 3, and can hide it")

    page.get_by_test_id("play-extra-Inside Comet Watch").click()
    page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    page.wait_for_function(
        "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && v.duration > 3; }",
        timeout=15_000,
    )
    page.get_by_test_id("close-player-btn").click()
    print("  the show's featurette plays from its Extras row")

    go(page, "watch", "movies")
    page.get_by_test_id("media-card-Lumen").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    page.get_by_test_id("play-extra-Trailer").wait_for(timeout=10_000)
    shot(page, "movie-extras", reveal=page.get_by_test_id("title-extras"))
    print("  the film's page has its trailer in Extras")
    bctx.close()


def listen_item(api, kind, title):
    items = api("GET", f"/api/v1/listen/items?kind={kind}")
    items = items.get("items", items) if isinstance(items, dict) else items
    return next((x for x in items if x["title"] == title), None)


def section_listen_metadata(ctx):
    api = ctx["api"]
    book = wait_until(lambda: listen_item(api, "audiobook", BOOK["title"]), 60, "the audiobook")

    def book_ready():
        d = api("GET", f"/api/v1/items/{book['id']}")
        meta = d.get("audiobook_meta") or {}
        return d if meta.get("narrator") and len(d["chapters"]) == 3 and d["summary"]["poster_artifact_id"] else None

    detail = wait_until(book_ready, 60, "the audiobook's Audnexus details")
    meta = detail["audiobook_meta"]
    assert (meta["author"], meta["narrator"], meta["series_name"], meta["series_index"], meta["asin"]) == (
        BOOK["author"], BOOK["narrator"], BOOK["series"], 1.0, BOOK["asin"]), meta
    assert [c["title"] for c in detail["chapters"]] == ["Opening Credits", "The Ring", "The Star"], detail["chapters"]
    assert detail["summary"]["overview"] == "A ring of glass around a dying star."
    print("  the audiobook has its narrator, series, chapters, summary and cover from Audnexus")

    episode = wait_until(lambda: listen_item(api, "podcast_episode", "The Long Wave"), 60, "the podcast episode")

    def episode_ready():
        d = api("GET", f"/api/v1/items/{episode['id']}")
        pm = d.get("podcast_meta") or {}
        return d if pm.get("show_name") == SHOW_NAME and d["summary"]["poster_artifact_id"] else None

    ep = wait_until(episode_ready, 60, "the show's directory name and artwork")
    assert ep["podcast_meta"]["episode_number"] == 12, ep["podcast_meta"]
    print("  the podcast episode is under the directory's show name, with its artwork and number")

    song = wait_until(lambda: listen_item(api, "track", "First Light"), 60, "the song")
    wait_until(
        lambda: (api("GET", f"/api/v1/items/{song['id']}").get("track_meta") or {}).get("lyrics_source") == "lrclib",
        60, "the song's LRCLIB lyrics")
    print("  the song has synced lyrics from LRCLIB")

    bctx, page, _ = sign_in(ctx, "listen")
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-audiobooks").click()
    page.get_by_test_id(f"audio-card-{BOOK['title']}").click(position={"x": 12, "y": 12})
    page.get_by_test_id("audiobook-page").wait_for(timeout=10_000)
    page.get_by_text(f"Narrated by {BOOK['narrator']}").wait_for(timeout=10_000)
    page.get_by_text(f"{BOOK['series']}, Book 1").wait_for(timeout=10_000)
    page.get_by_text("Chapters (3)").wait_for(timeout=10_000)
    shot(page, "audiobook-from-audnexus")
    print("  the audiobook's page shows its narrator, series and chapters")

    page.get_by_test_id("detail-back").click()
    page.get_by_test_id("browse-tile-songs").click()
    page.get_by_test_id("track-row-First Light").wait_for(timeout=10_000)
    page.get_by_test_id("track-row-First Light").locator("button").first.click()
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-sheet").wait_for(timeout=10_000)
    panel = page.get_by_test_id("synced-lyrics-panel")
    panel.wait_for(timeout=10_000)
    assert "We sing the first light in" in panel.inner_text(), panel.inner_text()
    page.get_by_test_id("lyrics-source").wait_for(timeout=5_000)
    shot(page, "lrclib-lyrics", reveal=panel)
    page.get_by_test_id("mini-player-expand").click()
    print("  Now Playing shows the song's synced lyrics and says they're from LRCLIB")
    bctx.close()


SECTIONS = [
    ("live_sync", section_live_sync),
    ("offline_replay", section_offline_replay),
    ("episode_names", section_episode_names),
    ("extras_missing", section_extras_missing),
    ("listen_metadata", section_listen_metadata),
]


def main():
    worker_bin = ROOT / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit("build the worker first: cargo build --bin prism-worker")
    only = {s for s in os.environ.get("PRISM_P6_ONLY", "").split(",") if s}
    test_data_root = os.environ.get("PRISM_TEST_DATA_DIR")
    if test_data_root:
        Path(test_data_root).mkdir(parents=True, exist_ok=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p6-e2e-", dir=test_data_root))
    data_dir = tmp_dir / "worker-data"
    media_dir = tmp_dir / "media"
    worker_log = tmp_dir / "worker.log"
    worker_proc = None
    log_fh = None
    tvmaze = None
    listen = None
    ok = False
    try:
        make_media(media_dir)
        tvmaze = start_tvmaze_mock()
        listen = start_listen_mock()
        port = pick_free_port()
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{port}"
        env["PRISM_DATA_DIR"] = str(data_dir)
        for svc in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "DEEZER", "AUDIBLE"):
            env[f"PRISM_{svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        env["PRISM_TVMAZE_API_BASE_URL"] = f"http://127.0.0.1:{tvmaze.server_address[1]}"
        listen_base = f"http://127.0.0.1:{listen.server_address[1]}"
        for svc in ("AUDNEXUS", "ITUNES", "LRCLIB"):
            env[f"PRISM_{svc}_API_BASE_URL"] = f"{listen_base}/{svc.lower()}"
        env.pop("PRISM_TMDB_API_KEY", None)
        env.pop("PRISM_ACOUSTID_API_KEY", None)
        log_fh = open(worker_log, "wb")
        worker_proc = subprocess.Popen([str(worker_bin)], env=env, stdout=log_fh, stderr=subprocess.STDOUT)
        base = f"http://127.0.0.1:{port}"
        for _ in range(120):
            try:
                with urllib.request.urlopen(f"{base}/api/v1/info", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("prism-worker failed to start")

        api = Api(base)
        auth = api("POST", "/api/v1/auth/bootstrap", {
            "setup_token": None, "username": "admin", "display_name": "Admin",
            "password": ADMIN_PASSWORD, "worker_display_name": "Phase 6 E2E",
        })
        api.token = auth["access_token"]
        local_src = api("POST", "/api/v1/admin/sources", {
            "name": "Local Media", "driver_kind": "local_fs", "storage_connection_id": None, "encrypt_s3": False,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media_dir), "access_mode": "read_only",
            "watch_enabled": False,
        })
        library = api("POST", "/api/v1/admin/libraries", {
            "name": "Phase 6 Library", "content_type": "mixed", "description": None,
            "default_upload_source_id": None, "default_upload_subpath": None,
            "sources": [
                {"source_id": local_src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False},
            ],
        })
        api.library_id = library["id"]

        page_errors: list[str] = []
        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True)
            ctx = {
                "base": base, "api": api, "browser": browser, "tmp": tmp_dir, "library": library,
                "media_dir": media_dir, "page_errors": page_errors,
            }
            for name, fn in SECTIONS:
                if only and name not in only:
                    continue
                print(f"=== {name} ===")
                fn(ctx)
            browser.close()
        if page_errors:
            raise AssertionError("page errors:\n" + "\n".join(page_errors))
        ok = True
        print("PHASE 6 PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if tvmaze:
            tvmaze.shutdown()
        if listen:
            listen.shutdown()
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        if log_fh:
            log_fh.close()
        if not ok and worker_log.exists():
            print("[debug] worker log tail:\n" + worker_log.read_bytes()[-6000:].decode(errors="replace"))
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 6 E2E worker and temp files cleaned up")


if __name__ == "__main__":
    main()
