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
  * review_tools: Pending lists a show's unmatched episodes and a folder's untagged songs as
    groups. One click accepts a group's suggestions (the mock iTunes suggests each song), another
    every confident one left, and "Identify show" files a whole group under the show picked in the
    search. On the show's page, Fix match re-files it under the other show of that name, and Edit
    details takes a poster the catalog offers. A film's title, summary and backdrop (uploaded) are
    edited and locked.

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
    # Review tools: a show's episodes under a name no catalog knows, and untagged songs.
    for n in (1, 2):
        webm(media_dir / "Downloads" / f"{PENDING_SHOW.replace(' ', '.')}.S01E0{n}.webm", 4, 600 + n * 20)
    for i, (title, (_, folder)) in enumerate(SONGS.items()):
        audio(media_dir / "Music" / folder / f"{title}.mp3", 6, 700 + i * 30)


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


# The show extras_missing is about: episode 4 airs in the future.
MOCK_SHOW = {
    "id": 501, "name": "Comet Watch", "premiered": "2018-02-01",
    "episodes": [(1, 1, "First Light", "2018-02-01"), (1, 2, "Perihelion", "2018-02-08"),
                 (1, 3, "Tail", "2018-02-15"), (1, 4, "Return", "2099-01-01")],
}
# review_tools: two shows of one name, a decade apart, each with pictures to pick from. The files
# are named after neither ("Lighthouse Keepers"), so they wait in Pending.
LAMPLIGHTERS = "The Lamplighters"
MOCK_SHOWS = {
    501: MOCK_SHOW,
    502: {"id": 502, "name": LAMPLIGHTERS, "premiered": "2010-04-01", "images": True,
          "episodes": [(1, 1, "Wick", "2010-04-01"), (1, 2, "Flame", "2010-04-08")]},
    503: {"id": 503, "name": LAMPLIGHTERS, "premiered": "2021-09-01", "images": True,
          "episodes": [(1, 1, "Dusk", "2021-09-01"), (1, 2, "Ember", "2021-09-08")]},
}
PENDING_SHOW = "Lighthouse Keepers"
# Untagged songs the mock iTunes knows by title: two in one folder, one on its own.
SONGS = {"Paper Moons": (7001, "Downloads"), "Salt Harbor": (7002, "Downloads"), "Copper Sky": (7003, "Singles")}
SONG_ARTIST = "Harbor Lights"


class TvMazeMock(BaseHTTPRequestHandler):
    """Just enough of TVmaze for a few shows: search, the show, its episodes and pictures."""

    def _json(self, body, status=200):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    @staticmethod
    def _show(show):
        return {"id": show["id"], "name": show["name"], "premiered": show["premiered"],
                "summary": "", "status": "Ended", "genres": [], "rating": {"average": 8.0}, "image": None,
                "network": {"name": "Net", "country": {"code": "US"}}}

    @staticmethod
    def _episode(show, season, number, name, airdate):
        return {"id": show["id"] * 1000 + season * 100 + number, "name": name, "season": season,
                "number": number, "airdate": airdate, "runtime": 1, "summary": "", "image": None}

    def _images(self, show):
        if not show.get("images"):
            return []
        base = f"http://127.0.0.1:{self.server.server_address[1]}/art/{show['id']}"

        def image(kind, name, main, w, h):
            return {"type": kind, "main": main,
                    "resolutions": {"original": {"url": f"{base}-{name}.png", "width": w, "height": h}}}

        return [image("poster", "poster", True, 400, 600), image("poster", "poster-alt", False, 400, 600),
                image("background", "background", True, 1280, 720), image("banner", "banner", False, 758, 140)]

    def do_GET(self):  # noqa: N802
        url = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(url.query).items()}
        parts = [p for p in url.path.split("/") if p]
        if parts == ["search", "shows"]:
            words = q.get("q", "").lower().split()
            hits = [s for s in MOCK_SHOWS.values()
                    if words and all(w in s["name"].lower().split() for w in words)]
            return self._json([{"score": 1.0, "show": self._show(s)} for s in hits])
        if url.path.startswith("/art/"):
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(PNG)))
            self.end_headers()
            self.wfile.write(PNG)
            return None
        show = MOCK_SHOWS.get(int(parts[1])) if len(parts) >= 2 and parts[0] == "shows" and parts[1].isdigit() else None
        if show:
            rest = parts[2:]
            if not rest:
                return self._json(self._show(show))
            if rest == ["images"]:
                return self._json(self._images(show))
            if rest == ["akas"]:
                return self._json([])
            if rest == ["episodes"]:
                return self._json([self._episode(show, *e) for e in show["episodes"]])
            if rest == ["episodebynumber"]:
                key = (int(q.get("season", 0)), int(q.get("number", 0)))
                found = next((e for e in show["episodes"] if (e[0], e[1]) == key), None)
                return self._json(self._episode(show, *found) if found else {}, 200 if found else 404)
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
            if q.get("media") == "music":
                hit = SONGS.get(q.get("term", ""))
                if not hit:
                    return self._json({"resultCount": 0, "results": []})
                return self._json({"resultCount": 1, "results": [{
                    "trackId": hit[0], "trackName": q["term"], "artistName": SONG_ARTIST,
                    "collectionId": 7100, "collectionName": "Tidewater", "trackTimeMillis": 6000,
                    "trackNumber": hit[0] - 7000, "releaseDate": "2020-05-01T07:00:00Z",
                    "artworkUrl100": f"{base}/art/tidewater/100x100bb.png", "primaryGenreName": "Folk"}]})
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
    page.on("response", lambda r: print(f"[{label}:http] {r.status} {r.request.method} {r.url}") if r.status >= 400 else None)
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


def pending_by_name(api):
    return {o["filename"]: o for o in api("GET", "/api/v1/pending")}


def series_named(api, title):
    return next((x for x in api("GET", "/api/v1/watch/home")["recent_series"] if x["title"] == title), None)


def section_review_tools(ctx):
    api = ctx["api"]
    episodes = [f"{PENDING_SHOW.replace(' ', '.')}.S01E0{n}.webm" for n in (1, 2)]
    songs = [f"{t}.mp3" for t in SONGS]

    def all_waiting():
        p = pending_by_name(api)
        if not all(f in p for f in episodes) or not all(p.get(f, {}).get("top_suggestion") for f in songs):
            return None
        return p

    pending = wait_until(all_waiting, 90, "the show's episodes and the songs' suggestions in Pending")
    assert {pending[f]["group_label"] for f in episodes} == {PENDING_SHOW}, [pending[f] for f in episodes]
    assert [pending[f]["episode_number"] for f in episodes] == [1, 2]
    folders = {pending[f]["group_label"] for f in songs}
    assert folders == {"Downloads", "Singles"}, folders
    print("  Pending groups the episodes by show and the songs by folder, each song with a suggestion")

    bctx, page, _ = sign_in(ctx, "review")
    go(page, "settings", "import")
    page.get_by_test_id("pending-refresh-btn").click()
    show_group = page.get_by_test_id(f"pending-group-{PENDING_SHOW}")
    show_group.wait_for(timeout=15_000)
    page.get_by_test_id("pending-group-Downloads").wait_for(timeout=10_000)
    # Copper Sky is alone in its folder: a row, not a group.
    assert page.get_by_test_id("pending-group-Singles").count() == 0
    confident = page.get_by_test_id("pending-accept-confident")
    assert "Accept 3 confident" == confident.get_attribute("aria-label"), confident.get_attribute("aria-label")
    shot(page, "pending-groups", reveal=show_group)

    # One group's suggestions, then every confident one left.
    page.get_by_test_id("pending-group-accept-Downloads").click()
    page.get_by_test_id("pending-group-Downloads").wait_for(state="detached", timeout=15_000)
    page.get_by_text("Identified 2 titles").wait_for(timeout=10_000)
    assert confident.get_attribute("aria-label") == "Accept 1 confident"
    confident.click()
    page.get_by_test_id("pending-row-Copper Sky.mp3").wait_for(state="detached", timeout=15_000)
    for title in SONGS:
        song = wait_until(lambda t=title: listen_item(api, "track", t), 30, f"the song {title}")
        meta = api("GET", f"/api/v1/items/{song['id']}")["track_meta"]
        assert meta["artist_name"] == SONG_ARTIST and meta["album_name"] == "Tidewater", meta
    print("  accepting the Downloads group, then every confident suggestion, files all three songs")

    # The whole show at once, under the show picked in the search.
    page.get_by_test_id(f"pending-group-identify-{PENDING_SHOW}").click()
    page.get_by_test_id("identify-modal").wait_for(timeout=5_000)
    page.get_by_test_id("identify-search-input").fill("Lamplighters")
    page.get_by_test_id("identify-search-btn").click()
    page.get_by_test_id("identify-result-503").wait_for(timeout=10_000)
    shot(page, "identify-show-group", phone=False)
    page.get_by_test_id("identify-result-502").click()
    show_group.wait_for(state="detached", timeout=20_000)
    show = wait_until(lambda: series_named(api, LAMPLIGHTERS), 30, "the identified show")
    detail = api("GET", f"/api/v1/items/{show['id']}")
    assert detail["external_ids"].get("tvmaze") == "502" and show["year"] == 2010, (detail["external_ids"], show)
    seasons = api("GET", f"/api/v1/items/{show['id']}/children")
    eps = api("GET", f"/api/v1/items/{seasons[0]['id']}/children")
    assert sorted((e["episode_number"], e["title"]) for e in eps) == [(1, "Wick"), (2, "Flame")], eps
    print("  Identify show files both episodes under The Lamplighters (2010), with their names")

    # Fix match: the other show of that name. The episodes move, keeping their numbers.
    go(page, "watch", "shows")
    page.get_by_test_id(f"media-card-{LAMPLIGHTERS}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    page.get_by_test_id("title-menu").click()
    shot(page, "title-menu", phone=False)
    page.get_by_test_id("title-menu-fix").click()
    page.get_by_test_id("identify-modal").wait_for(timeout=5_000)
    assert page.get_by_test_id("identify-search-input").input_value() == LAMPLIGHTERS
    page.get_by_test_id("identify-search-btn").click()
    page.get_by_test_id("identify-result-503").click()
    page.get_by_text(f"Matched to {LAMPLIGHTERS}").wait_for(timeout=15_000)
    page.get_by_test_id("play-episode-S01E02").wait_for(timeout=10_000)
    fixed = wait_until(
        lambda: (lambda s: s if s and api("GET", f"/api/v1/items/{s['id']}")["external_ids"].get("tvmaze") == "503" else None)(
            series_named(api, LAMPLIGHTERS)),
        30, "the show re-filed under 503")
    assert fixed["year"] == 2021, fixed
    seasons = api("GET", f"/api/v1/items/{fixed['id']}/children")
    eps = api("GET", f"/api/v1/items/{seasons[0]['id']}/children")
    assert sorted((e["episode_number"], e["title"]) for e in eps) == [(1, "Dusk"), (2, "Ember")], eps
    assert api("GET", f"/api/v1/items/{fixed['id']}")["metadata_locked"] is True
    page.get_by_text("2021").first.wait_for(timeout=10_000)
    print("  Fix match re-files the show under The Lamplighters (2021); the page follows it")

    # Edit details: a poster the catalog offers.
    before = api("GET", f"/api/v1/items/{fixed['id']}")["summary"]["poster_artifact_id"]
    page.get_by_test_id("title-menu").click()
    page.get_by_test_id("title-menu-edit").click()
    editor = page.get_by_test_id("metadata-editor")
    editor.wait_for(timeout=5_000)
    options = page.get_by_test_id("artwork-option-poster")
    options.first.wait_for(timeout=10_000)
    assert options.count() == 2, options.count()
    assert page.get_by_test_id("artwork-option-backdrop").count() == 1
    options.nth(1).click()
    assert options.nth(1).get_attribute("aria-pressed") == "true"
    shot(page, "metadata-editor-show")
    page.get_by_test_id("metadata-editor-save").click()
    editor.wait_for(state="detached", timeout=15_000)
    after = api("GET", f"/api/v1/items/{fixed['id']}")["summary"]["poster_artifact_id"]
    assert after and after != before, (before, after)
    print("  Edit details puts the catalog's other poster on the show")

    # A film: new title and summary, an uploaded backdrop, and the lock that keeps them.
    film = wait_until(
        lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == "Lumen"), None),
        60, "the film")
    go(page, "watch", "movies")
    page.get_by_test_id("media-card-Lumen").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    page.get_by_test_id("title-menu").click()
    page.get_by_test_id("title-menu-edit").click()
    editor.wait_for(timeout=5_000)
    lock = page.get_by_test_id("metadata-editor-lock")
    assert not lock.is_checked()
    page.get_by_test_id("edit-field-title").fill("Lumen: The Long Cut")
    page.get_by_test_id("edit-field-overview").fill("A lighthouse keeper's last winter, in full.")
    assert lock.is_checked(), "editing turns the lock on"
    page.get_by_test_id("artwork-file-backdrop").set_input_files(
        files=[{"name": "backdrop.png", "mimeType": "image/png", "buffer": PNG}])
    page.get_by_test_id("artwork-backdrop").get_by_text("Chosen").wait_for(timeout=10_000)
    shot(page, "metadata-editor-film")
    page.get_by_test_id("metadata-editor-save").click()
    editor.wait_for(state="detached", timeout=15_000)
    page.get_by_test_id("detail-title").filter(has_text="Lumen: The Long Cut").wait_for(timeout=10_000)
    d = api("GET", f"/api/v1/items/{film['id']}")
    assert d["summary"]["title"] == "Lumen: The Long Cut" and d["summary"]["overview"].startswith("A lighthouse"), d["summary"]
    assert d["summary"]["backdrop_artifact_id"] and d["metadata_locked"] is True, d["summary"]
    shot(page, "edited-film")
    print("  the film's new title, summary and uploaded backdrop are saved and locked")
    bctx.close()


SECTIONS = [
    ("live_sync", section_live_sync),
    ("offline_replay", section_offline_replay),
    ("episode_names", section_episode_names),
    ("extras_missing", section_extras_missing),
    ("listen_metadata", section_listen_metadata),
    ("review_tools", section_review_tools),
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
