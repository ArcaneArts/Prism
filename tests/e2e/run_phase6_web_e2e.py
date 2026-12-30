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
  * resume_on_launch: a film played 12 s in, an album played 12 s in and a book turned to its
    second chapter each come back after a reload on the same mode, section and page, the film and
    the song paused 5 s before where they were. A new browser (nothing saved in it) gets the
    same state from the worker. With "Open where I left off" turned off, a reload opens nothing.
  * link_renewal: Docker MinIO behind a plain S3 source and a worker handing out 20 s links. A film
    played straight from MinIO renews its link before it runs out and keeps playing past it, while
    the first link is refused by then. The next renewal recovers from a temporary outage while
    paused. Changing songs during a stalled renewal starts the next song at the beginning, at
    normal speed. Withdrawing library access stops both players until a fresh authorized retry.
  * scrubbing: the audio bar, Now Playing and the video player's bar scrub by mouse drag, finger
    drag and tap (phone width, touch events) and keys, seeking once on release; the video bar shows
    trickplay frames while dragging and ticks the intro.
  * audit_fixes: Cycle 0's screenshot defects, fixed: Settings > Watch and > Listen save the
    playback preferences (no Read page); Watch's focus ring isn't its red and a disabled button is
    muted; Movies' filters sit under the heading at phone and tablet widths; a square backdrop
    gives the cover hero and a wide one fills it (and resizing while the page recolors doesn't
    crash the tab); phone Now Playing covers the screen and closes; phone EPUB contents have a scrim.
  * first_run_setup: a second, empty worker. The new account gets setup instead of the app; "Set up
    later" puts it off for good on that browser. Another browser goes through it: a TMDB key, a
    library on a folder of songs, a book, a clip and junk, and the first scan's counts (four titles,
    one to look at, the junk in neither), then "Open Prism" for good.

Every browser but the one testing a new device starts from a launch state of its own (Watch home,
nothing open), so what one section leaves open doesn't follow the next one in.

The web UI is served from the worker's embedded dist: rebuild apps/web first.
"""

import datetime
import hashlib
import hmac
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, quote, urlparse

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from playwright.sync_api import sync_playwright  # noqa: E402

from run_phase2_web_e2e import pick_free_port, start_minio, stop_minio  # noqa: E402
from run_phase3_web_e2e import make_epub  # noqa: E402
from run_phase4_web_e2e import Api, go, wait_until  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
WORKER_BIN = ROOT / "target" / "debug" / "prism-worker"
ADMIN_PASSWORD = "prism-p6-pass-123"
SHOW = "Starbound"
# Resume on launch: a film and an album (MP3: this Chromium plays no AAC) long enough to rewind
# into, and a book with chapters to turn.
FILM = "Tidewater"
LONG_ALBUM = {"artist": "Slow Current", "album": "Long Tide", "title": "Undertow"}
PAPER_BOOK = "Paper Atlas"
# Link renewal: a film on MinIO, and how long the worker's links last.
RENEW_FILM = "Driftwood"
LINK_TTL_SECS = 20
S3_BUCKET = "prism-p6-e2e-bucket"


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
    webm(media_dir / "Movies" / f"{FILM} (2020)" / f"{FILM} (2020).webm", 30, 400)
    audio(media_dir / "Music" / LONG_ALBUM["artist"] / LONG_ALBUM["album"] / f"01 {LONG_ALBUM['title']}.mp3", 40, 290,
          tags={**LONG_ALBUM, "track": "1"})
    make_epub(media_dir / "Books" / f"{PAPER_BOOK}.epub", PAPER_BOOK, None, [
        ("Chapter One", "The map begins at the harbor."),
        ("Chapter Two", "Inland, the rivers fold like paper."),
        ("Chapter Three", "The last page is the sea again."),
    ])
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
        # (Some views change layout at phone width; Now Playing goes full screen.)
        page.wait_for_timeout(300)
        if reveal is not None:
            reveal.scroll_into_view_if_needed()
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(400)
            page.screenshot(path=str(Path(out) / f"p6-{device}-{name}-{scheme}.png"))
    page.set_viewport_size(size)
    page.emulate_media(color_scheme="light")
    page.wait_for_timeout(300)


def browser_message(message):
    return re.sub(r"(?:wss?|https?)://[^\s'\"]+", "(URL)", str(message))


def sign_in(ctx, label, username="admin", password=ADMIN_PASSWORD, new_device=False, touch=False, *, init_script=None):
    """A fresh browser context signed in through the auth screen; returns (context, page, token).

    Unless it plays a `new_device`, the browser gets a device id with a launch state of its own on
    the worker (Watch home, nothing open), so it doesn't open where another section's left off.
    """
    bctx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900}, has_touch=touch)
    if init_script:
        bctx.add_init_script(init_script)
    if not new_device and username == "admin":
        device = f"p6-{label}-{uuid.uuid4()}"
        # (about:blank has no local storage.)
        bctx.add_init_script(f"try {{ localStorage.setItem('prism_offline_device_id', {json.dumps(device)}); }} catch {{}}")
        now = datetime.datetime.now(datetime.timezone.utc).isoformat()
        ctx["api"]("PUT", "/api/v1/me/launch-state", {
            "device_id": device, "platform": "web", "client_updated_at": now,
            "state": {"v": 1, "mode": "watch", "section": "home", "pages": [], "open": None, "audio": None, "savedAt": now},
        })
    page = bctx.new_page()
    page.on("console", lambda m: print(f"[{label}:{m.type}] {browser_message(m.text)}") if m.type == "error" else None)
    page.on("pageerror", lambda e: ctx["page_errors"].append(f"{label}: {browser_message(e)}"))
    page.on("crash", lambda _: print(f"[{label}] THE PAGE CRASHED", flush=True))
    page.on("response", lambda r: print(f"[{label}:http] {r.status} {r.request.method} {r.request.resource_type}") if r.status >= 400 else None)
    page.goto(ctx["base"], wait_until="networkidle")
    page.get_by_test_id("auth-username").fill(username)
    page.get_by_test_id("auth-password").fill(password)
    page.get_by_test_id("auth-submit").click()
    # A new device opens wherever the account's last device was, maybe not on Watch.
    page.get_by_test_id("desktop-sidebar" if new_device else "watch-tab").wait_for(state="attached", timeout=60_000)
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
    continuing = tv.get_by_test_id("watch-continue")
    continuing.get_by_test_id("media-card-Pilot").wait_for(timeout=10_000)
    assert continuing.get_by_test_id("media-card-Pilot-play").is_visible()
    assert continuing.get_by_role("progressbar").get_attribute("aria-valuenow") == "40"
    print(f"  Continue watching updated on the second browser in {time.time() - started:.1f}s")
    shot(tv, "live-continue-watching", reveal=continuing)

    # The kids profile's page hears nothing about the main profile's progress.
    kid.wait_for_timeout(3000)
    assert kid.get_by_test_id("watch-continue").count() == 0, "the kids profile got the main profile's progress"

    # Finishing it on the phone takes it off the TV's shelf, again without a reload.
    put_progress_from(phone, pilot["id"], 4000, 1.0, completed=True)
    continuing.wait_for(state="detached", timeout=10_000)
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


def media_state(page, testid):
    """The `<video>` or `<audio>`'s position (s), whether it's paused, and its source."""
    return page.evaluate(
        """(id) => { const el = document.querySelector(`[data-testid="${id}"]`);
                     return el && el.readyState > 0
                       ? { t: el.currentTime, paused: el.paused, src: el.currentSrc, error: el.error && el.error.code }
                       : null; }""",
        testid,
    )


def play_until(page, testid, seconds):
    """Waits until the element has played `seconds` in; returns its position."""
    state = wait_until(
        lambda: (lambda m: m if m and not m["paused"] and m["t"] >= seconds else None)(media_state(page, testid)),
        seconds + 30, f"{testid} to play {seconds}s in")
    return state["t"]


def reopened_at(page, testid):
    """The element's position once it has loaded again (paused, so it stays put)."""
    wait_until(lambda: media_state(page, testid), 20, f"{testid} to load again")
    page.wait_for_timeout(1500)
    return media_state(page, testid)


def where(page):
    """The mode and section the sidebar shows."""
    return page.evaluate(
        """() => { const bar = document.querySelector('[data-testid="desktop-sidebar"]');
                   const on = bar && bar.querySelector('[aria-current="page"]');
                   const id = (on && on.dataset.testid) || '';
                   return [bar && bar.dataset.mode, id.includes('-sub-') ? id.split('-sub-')[1] : on && on.dataset.section]; }""")


def section_resume_on_launch(ctx):
    api = ctx["api"]
    wait_until(lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == FILM), None),
               60, "the film")
    wait_until(lambda: listen_item(api, "track", LONG_ALBUM["title"]), 60, "the song")
    bctx, page, _ = sign_in(ctx, "resume")

    # A film, 12 s in, on its page under Watch > Movies.
    go(page, "watch", "movies")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("movie-page").wait_for(timeout=10_000)
    page.get_by_test_id("detail-play-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    left = play_until(page, "prism-video-element", 12)
    page.reload(wait_until="networkidle")
    page.get_by_test_id("video-player-modal").wait_for(timeout=15_000)
    back = reopened_at(page, "prism-video-element")
    assert back["paused"], f"the film came back playing: {back}"
    assert abs(back["t"] - (left - 5)) < 1.5, f"left at {left:.1f}s, came back at {back['t']:.1f}s"
    assert where(page) == ["watch", "movies"], where(page)
    assert page.get_by_test_id("movie-page").count() == 1, "the film's page isn't under the player"
    print(f"  the film left at {left:.1f}s came back paused at {back['t']:.1f}s on its page in Watch > Movies")
    shot(page, "resume-film-paused")
    page.get_by_test_id("close-player-btn").click()

    # An album, 12 s in, on its page under Listen > Browse.
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-albums").click()
    page.get_by_test_id(f"audio-card-{LONG_ALBUM['album']}").click(position={"x": 12, "y": 12})
    page.get_by_test_id("album-page").wait_for(timeout=10_000)
    page.get_by_test_id("detail-play-btn").click()
    heard = play_until(page, "prism-audio-element", 12)
    page.reload(wait_until="networkidle")
    page.get_by_test_id("album-page").wait_for(timeout=15_000)
    page.get_by_test_id("mini-player").wait_for(timeout=10_000)
    again = reopened_at(page, "prism-audio-element")
    assert again["paused"], f"the song came back playing: {again}"
    assert abs(again["t"] - (heard - 5)) < 1.5, f"left at {heard:.1f}s, came back at {again['t']:.1f}s"
    assert where(page) == ["listen", "music"], where(page)
    assert LONG_ALBUM["title"] in page.get_by_test_id("mini-player-title").inner_text()
    print(f"  the song left at {heard:.1f}s came back paused at {again['t']:.1f}s on its album's page in Listen")
    shot(page, "resume-album-paused")

    # A book turned to its second chapter, with the song still in the bar.
    go(page, "read", "library")
    page.get_by_test_id(f"book-card-{PAPER_BOOK}").first.click()
    viewport = '[data-testid="epub-content-viewport"]'
    page.wait_for_function(f"() => document.querySelector('{viewport}')?.innerText.includes('Chapter One')", timeout=15_000)
    page.get_by_test_id("epub-next-btn").click()
    page.wait_for_function(f"() => document.querySelector('{viewport}')?.innerText.includes('rivers fold')", timeout=10_000)
    page.wait_for_timeout(800)
    page.reload(wait_until="networkidle")
    page.wait_for_function(f"() => document.querySelector('{viewport}')?.innerText.includes('rivers fold')", timeout=15_000)
    assert where(page) == ["read", "library"], where(page)
    bar = reopened_at(page, "prism-audio-element")
    assert bar["paused"] and abs(bar["t"] - again["t"]) < 1.0, f"the paused song moved: {again} -> {bar}"
    print("  the book came back open at chapter two in Read > Library, the song still paused in the bar")
    shot(page, "resume-book-reader")

    # A browser with nothing saved gets it all from the worker.
    page.goto("about:blank")
    wait_until(
        lambda: (lambda s: s if s and (s["state"].get("open") or {}).get("kind") == "book" and s["state"].get("audio") else None)(
            api("GET", "/api/v1/me/launch-state?device_id=nowhere&platform=web")),
        20, "the worker to hold the open book")
    bctx.close()
    fresh_ctx, fresh, _ = sign_in(ctx, "new-device", new_device=True)
    fresh.wait_for_function(f"() => document.querySelector('{viewport}')?.innerText.includes('rivers fold')", timeout=20_000)
    assert where(fresh) == ["read", "library"], where(fresh)
    fresh.get_by_test_id("mini-player").wait_for(timeout=10_000)
    elsewhere = reopened_at(fresh, "prism-audio-element")
    assert elsewhere["paused"] and abs(elsewhere["t"] - again["t"]) < 1.0, f"{again} -> {elsewhere}"
    print("  a new browser opened the book at chapter two with the song paused at the same spot (from the worker)")

    # Turned off on this device, a reload opens nothing (the section stays, as before Phase 6).
    fresh.get_by_test_id("close-epub-btn").click()
    go(fresh, "settings", "general")
    switch = fresh.get_by_test_id("settings-resume-on-launch")
    assert switch.is_checked()
    switch.uncheck()
    shot(fresh, "settings-resume-off", reveal=switch)
    go(fresh, "read", "library")
    fresh.get_by_test_id(f"book-card-{PAPER_BOOK}").first.click()
    fresh.wait_for_function(f"() => document.querySelector('{viewport}')?.innerText.includes('rivers fold')", timeout=15_000)
    fresh.wait_for_timeout(1500)
    fresh.reload(wait_until="networkidle")
    fresh.get_by_test_id("desktop-sidebar").wait_for(timeout=15_000)
    fresh.wait_for_timeout(2000)
    assert fresh.locator(viewport).count() == 0, "the book reopened with Open where I left off turned off"
    assert fresh.get_by_test_id("mini-player").count() == 0, "the audio bar came back with it turned off"
    assert where(fresh) == ["read", "library"], where(fresh)
    print("  with Open where I left off turned off, a reload keeps the section but opens no book or audio")
    fresh_ctx.close()


def scrub_box(page, testid):
    """The scrub bar's box: the left edge, width and middle line."""
    page.get_by_test_id(testid).wait_for(timeout=10_000)
    box = page.get_by_test_id(testid).bounding_box()
    assert box and box["width"] > 100, f"{testid}: {box}"
    return box["x"], box["width"], box["y"] + box["height"] / 2


def scrub_state(page, testid):
    """Whether the bar is mid-drag, where its playhead is (ms) and the preview's time, if one shows."""
    return page.evaluate(
        """(id) => { const bar = document.querySelector(`[data-testid="${id}"]`);
                     const pre = document.querySelector(`[data-testid="${id}-preview"]`);
                     return { dragging: bar.dataset.dragging === 'true', at: Number(bar.dataset.positionMs),
                              preview: pre ? Number(pre.dataset.timeMs) : null }; }""",
        testid,
    )


def mouse_drag(page, testid, start, end, during=None):
    """Drags the bar from one fraction of its width to another with the mouse; `during` runs before
    letting go and its result is returned."""
    x, width, y = scrub_box(page, testid)
    page.mouse.move(x + width * start, y)
    page.mouse.down()
    page.mouse.move(x + width * end, y, steps=8)
    page.wait_for_timeout(150)
    seen = during() if during else None
    page.mouse.up()
    return seen


def touch_drag(page, cdp, testid, start, end, during=None):
    """The same with a finger (Chrome's touch input, so the bar sees touch pointer events)."""
    x, width, y = scrub_box(page, testid)
    cdp.send("Input.dispatchTouchEvent", {"type": "touchStart", "touchPoints": [{"x": x + width * start, "y": y}]})
    for i in range(1, 9):
        cdp.send("Input.dispatchTouchEvent",
                 {"type": "touchMove", "touchPoints": [{"x": x + width * (start + (end - start) * i / 8), "y": y}]})
        page.wait_for_timeout(25)
    page.wait_for_timeout(150)
    seen = during() if during else None
    cdp.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})
    return seen


def touch_tap(cdp, page, testid, at):
    x, width, y = scrub_box(page, testid)
    cdp.send("Input.dispatchTouchEvent", {"type": "touchStart", "touchPoints": [{"x": x + width * at, "y": y}]})
    cdp.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})


def audio_at(page, seconds, what, within=1.5):
    """Waits for the audio to be near `seconds` (it plays on, so a little past counts)."""
    return wait_until(
        lambda: (lambda m: m if m and seconds - 0.5 <= m["t"] <= seconds + within else None)(
            media_state(page, "prism-audio-element")),
        10, what)["t"]


def section_scrubbing(ctx):
    """Issue #1: drag, tap and keyboard scrubbing on the audio bar and Now Playing, by mouse and by
    finger at phone width; the video bar previews trickplay frames while dragging, ticks the intro."""
    api = ctx["api"]
    song = wait_until(lambda: listen_item(api, "track", LONG_ALBUM["title"]), 60, "the song")
    duration = song.get("duration_ms") or 40_000
    bctx, page, _ = sign_in(ctx, "scrub")

    def play_song(pg):
        go(pg, "listen", "music")
        pg.get_by_test_id("browse-tile-albums").click()
        pg.get_by_test_id(f"audio-card-{LONG_ALBUM['album']}").click(position={"x": 12, "y": 12})
        pg.get_by_test_id("album-page").wait_for(timeout=10_000)
        pg.get_by_test_id("detail-play-btn").click()
        play_until(pg, "prism-audio-element", 1)

    # The audio bar's edge: the playhead and a time bubble follow the mouse; it seeks on release.
    play_song(page)
    before = media_state(page, "prism-audio-element")["t"]
    mid = mouse_drag(page, "mini-player-scrub", 0.1, 0.4, lambda: {
        **scrub_state(page, "mini-player-scrub"),
        "t": media_state(page, "prism-audio-element")["t"],
        "clock": page.get_by_test_id("mini-player-time").inner_text(),
    })
    want = 0.4 * duration
    assert mid["dragging"] and abs(mid["at"] - want) < 1500 and abs(mid["preview"] - want) < 1500, mid
    assert mid["t"] < before + 3, f"the bar sought before letting go: {before:.1f}s -> {mid}"
    assert mid["clock"].startswith(f"0:{int(want / 1000):02d}"), mid
    at = audio_at(page, want / 1000, "the drag on the audio bar to seek")
    assert not scrub_state(page, "mini-player-scrub")["dragging"]
    print(f"  dragging the audio bar showed {mid['clock']} under the mouse without seeking, then sought to {at:.1f}s")

    # Keys: arrows move 5 s.
    page.get_by_test_id("mini-player-scrub").focus()
    start = media_state(page, "prism-audio-element")["t"]
    page.keyboard.press("ArrowLeft")
    back = audio_at(page, start - 5, "ArrowLeft to go back 5 s")
    print(f"  ArrowLeft on the bar went from {start:.1f}s back to {back:.1f}s")

    # Now Playing: the same bar with a knob and elapsed / remaining under it.
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-scrub").wait_for(timeout=10_000)
    shown = {}

    def mid_sheet():
        shown.update(scrub_state(page, "now-playing-scrub"), clock=page.get_by_test_id("now-playing-time").inner_text())
        if os.environ.get("PRISM_P6_SHOTS"):
            for scheme in ("light", "dark"):
                page.emulate_media(color_scheme=scheme)
                page.wait_for_timeout(250)
                page.screenshot(path=str(Path(os.environ["PRISM_P6_SHOTS"]) / f"p6-desktop-scrub-dragging-{scheme}.png"))
            page.emulate_media(color_scheme="light")
        return shown

    mouse_drag(page, "now-playing-scrub", 0.6, 0.25, mid_sheet)
    want = 0.25 * duration
    assert shown["dragging"] and abs(shown["at"] - want) < 1500, shown
    assert shown["clock"].startswith(f"0:{int(want / 1000):02d}"), shown
    at = audio_at(page, want / 1000, "the drag in Now Playing to seek")
    print(f"  dragging in Now Playing showed {shown['clock'].split()[0]} elapsed, then sought to {at:.1f}s")
    shot(page, "scrub-now-playing", phone=False)
    bctx.close()

    # A phone: a finger drags the bar (the page doesn't scroll), and a tap jumps.
    tctx, phone, _ = sign_in(ctx, "scrub-touch", touch=True)
    play_song(phone)
    phone.set_viewport_size({"width": 390, "height": 844})
    phone.wait_for_timeout(400)
    cdp = tctx.new_cdp_session(phone)
    scroll = phone.evaluate("() => window.scrollY")
    mid = touch_drag(phone, cdp, "mini-player-scrub", 0.15, 0.7, lambda: {
        **scrub_state(phone, "mini-player-scrub"), "t": media_state(phone, "prism-audio-element")["t"]})
    want = 0.7 * duration
    assert mid["dragging"] and abs(mid["at"] - want) < 2000 and mid["preview"] is not None, mid
    assert mid["t"] < want / 1000 - 5, f"the bar sought before the finger lifted: {mid}"
    at = audio_at(phone, want / 1000, "the finger drag on the audio bar to seek", within=2.5)
    assert phone.evaluate("() => window.scrollY") == scroll, "the page scrolled under the finger"
    touch_tap(cdp, phone, "mini-player-scrub", 0.2)
    tapped = audio_at(phone, 0.2 * duration / 1000, "a tap on the audio bar to seek", within=2.5)
    print(f"  at phone width a finger drag sought to {at:.1f}s (no seek until lifted, no scroll); a tap to {tapped:.1f}s")

    phone.get_by_test_id("mini-player-expand").click()
    phone.get_by_test_id("now-playing-scrub").wait_for(timeout=10_000)
    shown.clear()

    def mid_phone():
        shown.update(scrub_state(phone, "now-playing-scrub"))
        if os.environ.get("PRISM_P6_SHOTS"):
            for scheme in ("light", "dark"):
                phone.emulate_media(color_scheme=scheme)
                phone.wait_for_timeout(250)
                phone.screenshot(path=str(Path(os.environ["PRISM_P6_SHOTS"]) / f"p6-phone-scrub-dragging-{scheme}.png"))
            phone.emulate_media(color_scheme="light")
        return shown

    touch_drag(phone, cdp, "now-playing-scrub", 0.2, 0.55, mid_phone)
    want = 0.55 * duration
    assert shown["dragging"] and abs(shown["at"] - want) < 2000, shown
    at = audio_at(phone, want / 1000, "the finger drag in Now Playing to seek", within=2.5)
    hit = phone.get_by_test_id("now-playing-scrub").bounding_box()["height"]
    assert hit >= 30, f"the phone touch target is {hit}px tall"
    print(f"  a finger drag in Now Playing sought to {at:.1f}s; the bar's touch target is {hit:.0f}px tall")
    tctx.close()

    # Video: dragging shows the trickplay frame under the pointer, the intro is ticked, and the
    # film seeks on release.
    film = wait_until(lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == FILM), None),
                      60, "the film")
    wait_until(lambda: api("GET", f"/api/v1/items/{film['id']}").get("trickplay_vtt_artifact_id"), 120, "the film's trickplay")
    api("PUT", f"/api/v1/items/{film['id']}/markers/intro", {"marker_type": "intro", "start_ms": 3000, "end_ms": 8000})
    vctx, video, _ = sign_in(ctx, "scrub-video")
    go(video, "watch", "movies")
    video.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    video.get_by_test_id("movie-page").wait_for(timeout=10_000)
    video.get_by_test_id("detail-play-btn").click()
    video.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    play_until(video, "prism-video-element", 1)
    video.get_by_test_id("trickplay-scrub").locator('[data-testid="scrub-mark"]').wait_for(timeout=10_000)
    shown.clear()

    def mid_video():
        shown.update(scrub_state(video, "trickplay-scrub"),
                     frame=video.get_by_test_id("trickplay-preview").count(),
                     t=media_state(video, "prism-video-element")["t"])
        if os.environ.get("PRISM_P6_SHOTS"):
            for scheme in ("light", "dark"):
                video.emulate_media(color_scheme=scheme)
                video.wait_for_timeout(250)
                video.screenshot(path=str(Path(os.environ["PRISM_P6_SHOTS"]) / f"p6-desktop-scrub-video-{scheme}.png"))
            video.emulate_media(color_scheme="light")
        return shown

    mouse_drag(video, "trickplay-scrub", 0.1, 0.7, mid_video)
    film_ms = video.evaluate("() => document.querySelector('[data-testid=\"prism-video-element\"]').duration * 1000")
    assert shown["dragging"] and shown["frame"] == 1 and abs(shown["preview"] - 0.7 * film_ms) < 1500, shown
    assert shown["t"] < 0.7 * film_ms / 1000 - 5, f"the film sought before letting go: {shown}"
    landed = wait_until(
        lambda: (lambda m: m if m and abs(m["t"] - 0.7 * film_ms / 1000) < 2 else None)(media_state(video, "prism-video-element")),
        10, "the film to seek on release")["t"]
    print(f"  the film's bar showed a trickplay frame mid-drag, ticks the intro, and sought to {landed:.1f}s on release")
    vctx.close()


def sigv4(host, method, path, body=b"", access_key="prismminio", secret_key="prismminiosecret"):
    """One signed S3 request to MinIO; returns the status (raises on an error status)."""
    now = datetime.datetime.now(datetime.timezone.utc)
    amz_date, day, region = now.strftime("%Y%m%dT%H%M%SZ"), now.strftime("%Y%m%d"), "us-east-1"
    payload_hash = hashlib.sha256(body).hexdigest()
    path = quote(path, safe="/-_.~")
    headers = {"host": host, "x-amz-content-sha256": payload_hash, "x-amz-date": amz_date}
    signed = ";".join(sorted(headers))
    canonical = "\n".join([method, path, "", "".join(f"{k}:{headers[k]}\n" for k in sorted(headers)), signed, payload_hash])
    scope = f"{day}/{region}/s3/aws4_request"
    to_sign = f"AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{hashlib.sha256(canonical.encode()).hexdigest()}"

    def mac(key, msg):
        return hmac.new(key, msg.encode(), hashlib.sha256).digest()

    key = mac(mac(mac(mac(("AWS4" + secret_key).encode(), day), region), "s3"), "aws4_request")
    signature = hmac.new(key, to_sign.encode(), hashlib.sha256).hexdigest()
    req = urllib.request.Request(f"http://{host}{path}", data=body, method=method, headers={
        "x-amz-content-sha256": payload_hash, "x-amz-date": amz_date,
        "Authorization": f"AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed}, Signature={signature}",
    })
    with urllib.request.urlopen(req, timeout=15) as r:
        return r.status


def status_of(url):
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers={"Range": "bytes=0-0"}), timeout=10) as r:
            return r.status
    except urllib.error.HTTPError as e:
        return e.code


def next_during_renewal(ctx, host, title):
    wait_until(lambda: listen_item(ctx["api"], "track", title), 60, "the song on MinIO")
    bctx, page, _ = sign_in(ctx, "renew-audio")
    held = []
    try:
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        for name in (title, LONG_ALBUM["title"]):
            page.get_by_test_id(f"track-row-{name}").get_by_role("button", name="Add to queue").click()
        play_until(page, "prism-audio-element", 0.5)
        first = media_state(page, "prism-audio-element")
        assert host in first["src"], "the first song didn't play straight from MinIO"
        page.route(f"http://{host}/**", lambda route: held.append(route)
                   if route.request.url != first["src"] and route.request.resource_type == "media" else route.continue_())
        player = page.get_by_test_id("prism-audio-element")
        player.evaluate("audio => { audio.playbackRate = 1.25; }")
        wait_until(lambda: page.wait_for_timeout(20) or held, LINK_TTL_SECS + 5, "renewed audio request")
        page.get_by_test_id("mini-player").get_by_role("button", name="Next", exact=True).click()
        page.wait_for_function("""host => {
            const audio = document.querySelector('[data-testid="prism-audio-element"]');
            return audio.readyState >= 2 && !audio.currentSrc.includes(host) && !audio.paused && audio.currentTime > 0.25;
        }""", arg=host, timeout=10_000)
        assert page.get_by_test_id("mini-player-title").inner_text() == LONG_ALBUM["title"]
        position, speed = player.evaluate("audio => [audio.currentTime, audio.playbackRate]")
        assert position < 2 and speed == 1, f"Next inherited the old song's position or speed: {position:.2f}s at {speed}x"
        print(f"  Next during a delayed renewal: the local song played from the start ({position:.2f}s at {speed}x)")
    finally:
        for route in held:
            route.abort()
        bctx.close()


def denied_renewal(ctx, library_id, title, host):
    api = ctx["api"]
    member = api("POST", "/api/v1/admin/users", {
        "username": "renewal-member", "display_name": "Listener", "password": ADMIN_PASSWORD,
        "is_admin": False, "content_rating_limit": None, "max_bitrate_bps": None,
    })
    grants = f"/api/v1/admin/users/{member['id']}/permissions"
    allowed = {"permissions": [{
        "library_id": library_id, "access_level": "read", "can_delete": False, "can_download": False,
    }]}
    api("PUT", grants, allowed)
    bctx, page, _ = sign_in(ctx, "renew-member", username=member["username"])
    try:
        renewals, sessions = [], []

        def observe(response):
            if response.url.endswith("/renew"):
                renewals.append(response.status)
            if response.url.endswith("/playback/session"):
                sessions.append(response.status)

        page.on("response", observe)
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        page.get_by_test_id(f"track-row-{title}").get_by_role("button", name=f"Play {title}").click()
        play_until(page, "prism-audio-element", 0.5)
        sound = page.get_by_test_id("prism-audio-element")
        sound.evaluate("""audio => {
            audio.addEventListener('timeupdate', () => {
                if (audio.currentTime > 0) audio.dataset.lastPlayingTime = String(audio.currentTime);
            });
            audio.currentTime = 8.25;
        }""")
        play_until(page, "prism-audio-element", 8.5)
        go(page, "watch", "movies")
        page.get_by_test_id(f"media-card-{RENEW_FILM}").first.click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").click()
        play_until(page, "prism-video-element", 0.5)
        video = page.get_by_test_id("prism-video-element")
        video.evaluate("video => { video.pause(); video.currentTime = 9.25; video.playbackRate = 1.25; }")
        page.wait_for_function("video => !video.seeking && video.readyState >= 2", arg=video.element_handle())
        api("PUT", grants, {"permissions": []})
        alert = page.get_by_test_id("video-player-modal").get_by_role("alert")
        alert.wait_for(timeout=(LINK_TTL_SECS + 5) * 1000)
        assert "renew" in alert.inner_text() and video.count() == 0
        page.wait_for_function("audio => audio.paused && !audio.hasAttribute('src')", arg=sound.element_handle())
        assert "renew" in page.get_by_test_id("mini-player-subtitle").inner_text()
        last_heard = float(sound.get_attribute("data-last-playing-time"))
        page.evaluate("document.dispatchEvent(new Event('visibilitychange'))")
        page.wait_for_timeout(1250)
        assert renewals == [403, 403] and sessions == [200, 200], (renewals[:8], sessions[:8])

        api("PUT", grants, allowed)
        page.get_by_role("button", name="Retry playback").click()
        restored = reopened_at(page, "prism-video-element")
        assert restored["paused"] and abs(restored["t"] - 9.25) < 0.1 and host in restored["src"]
        assert video.evaluate("video => video.playbackRate") == 1.25
        page.get_by_test_id("close-player-btn").click()
        page.get_by_test_id("mini-player-toggle").click()
        heard = play_until(page, "prism-audio-element", 0.25)
        assert abs(heard - last_heard) < 1 and host in media_state(page, "prism-audio-element")["src"], (last_heard, heard)
        assert "renew" not in page.get_by_test_id("mini-player-subtitle").inner_text()
        assert sessions == [200, 200, 200, 200], sessions[:8]
        print(f"  denial: one 403 per player, fresh sessions restored paused video at 9.25s and audio at {heard:.2f}s after {last_heard:.2f}s")
    finally:
        bctx.close()


def plain_s3_library(api, host):
    conn = api("POST", "/api/v1/admin/storage-connections", {
        "name": "MinIO P6", "endpoint_url": f"http://{host}", "presign_public_endpoint_url": None,
        "region": "us-east-1", "bucket": S3_BUCKET, "path_style": True,
        "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
    })
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Plain S3", "driver_kind": "s3", "storage_connection_id": conn["id"], "encrypt_s3": False,
        "s3_filename_mode": "plaintext", "root_path_or_prefix": "media", "access_mode": "read_only",
        "watch_enabled": False,
    })
    return api("POST", "/api/v1/admin/libraries", {
        "name": "Phase 6 S3", "content_type": "mixed", "description": None,
        "default_upload_source_id": None, "default_upload_subpath": None,
        "sources": [{"source_id": source["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False}],
    })


def section_link_renewal(ctx):
    api = ctx["api"]
    minio_id, port = start_minio(ctx["tmp"])
    host = f"127.0.0.1:{port}"
    try:
        wait_until(lambda: sigv4(host, "PUT", f"/{S3_BUCKET}") == 200, 60, "MinIO to take the bucket", interval_s=0.5)
        film = ctx["tmp"] / "s3" / f"{RENEW_FILM} (2021).webm"
        webm(film, 90, 420)
        key = f"/{S3_BUCKET}/media/Movies/{RENEW_FILM} (2021)/{film.name}"
        assert sigv4(host, "PUT", key, film.read_bytes()) == 200
        title = "Incoming Tide"
        song = ctx["tmp"] / "s3" / f"01 {title}.mp3"
        audio(song, 55, 510, tags={"title": title, "artist": "Blue Shoal", "album": "Shorelines", "track": "1"})
        assert sigv4(host, "PUT", f"/{S3_BUCKET}/media/Music/Blue Shoal/Shorelines/{song.name}", song.read_bytes()) == 200
        library = plain_s3_library(api, host)
        wait_until(lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == RENEW_FILM), None),
                   90, "the film on MinIO")

        bctx, page, _ = sign_in(ctx, "renew")
        renewals = []
        page.on("response", lambda r: renewals.append(r.status) if r.url.endswith("/renew") else None)
        go(page, "watch", "movies")
        page.get_by_test_id(f"media-card-{RENEW_FILM}").first.click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").click()
        page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
        first = wait_until(lambda: media_state(page, "prism-video-element"), 20, "the film to load")
        assert host in first["src"], "not played straight from MinIO"
        next_during_renewal(ctx, host, title)
        played = play_until(page, "prism-video-element", LINK_TTL_SECS + 6)
        now = media_state(page, "prism-video-element")
        assert renewals and all(s == 200 for s in renewals), f"renewals: {renewals}"
        assert now["src"] != first["src"] and host in now["src"], "the source wasn't swapped for the renewed link"
        assert not now["error"] and not now["paused"], (now["error"], now["paused"])
        assert status_of(first["src"]) == 403, "the first link still works past its lifetime"
        print(f"  {len(renewals)} renewal(s); played to {played:.1f}s on {LINK_TTL_SECS}s links, the first link now refused")
        player = page.get_by_test_id("prism-video-element")
        paused_at = player.evaluate("video => { video.pause(); video.playbackRate = 1.25; return video.currentTime; }")
        attempts = []

        def outage(route):
            attempts.append(time.monotonic())
            if len(attempts) == 1:
                route.fulfill(status=503, json={"message": "Temporary outage"})
            else:
                route.continue_()

        page.route("**/api/v1/playback/session/*/renew", outage)
        wait_until(lambda: (state := media_state(page, "prism-video-element")) and state["src"] != now["src"],
                   LINK_TTL_SECS + 5, "the paused film to load its next link")
        page.wait_for_timeout(750)
        after = media_state(page, "prism-video-element")
        assert renewals[-2:] == [503, 200] and len(attempts) == 2 and attempts[1] - attempts[0] >= 0.95, renewals[:8]
        assert not after["error"] and host in after["src"] and renewals[-1] == 200
        assert after["paused"] and abs(after["t"] - paused_at) < 0.1, f"paused film moved: {paused_at:.2f}s to {after['t']:.2f}s"
        assert player.evaluate("video => video.playbackRate") == 1.25
        player.evaluate("video => video.play()")
        play_until(page, "prism-video-element", paused_at + 0.5)
        print(f"  the next renewal retried after {attempts[1]-attempts[0]:.2f}s and kept the film paused at {paused_at:.2f}s at 1.25x")
        bctx.close()
        denied_renewal(ctx, library["id"], title, host)
    finally:
        stop_minio(minio_id)


AUDIT_SIZES = (("phone", 390, 844), ("tablet", 820, 1180), ("desktop", 1280, 900), ("wide", 1920, 1080))
PHONE_SIZE = (("phone", 390, 844),)


def shot_at(page, name, sizes=AUDIT_SIZES):
    """Light and dark screenshots at the given widths (all four audit widths by default) when
    PRISM_P6_SHOTS is set."""
    out = os.environ.get("PRISM_P6_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    size = page.viewport_size
    for device, width, height in sizes:
        page.set_viewport_size({"width": width, "height": height})
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(400)
            page.screenshot(path=str(Path(out) / f"p6-{device}-{name}-{scheme}.png"))
    page.set_viewport_size(size)
    page.emulate_media(color_scheme="light")
    page.wait_for_timeout(300)


def wide_png() -> bytes:
    """A 1920×1080 still: wide and sharp enough to be a detail page's backdrop."""
    return subprocess.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=1", "-frames:v", "1",
        "-f", "image2pipe", "-c:v", "png", "-",
    ], check=True, capture_output=True).stdout


def same_color(page, a, b):
    """Whether two CSS colors (custom properties allowed) compute to the same color on the page."""
    return page.evaluate(
        """([a, b]) => {
             const probe = (c) => { const el = document.createElement('div'); el.style.color = c;
               document.body.appendChild(el); const v = getComputedStyle(el).color; el.remove(); return v; };
             return probe(a) === probe(b);
           }""",
        [a, b],
    )


def section_audit_fixes(ctx):
    """Cycle 0's screenshot defects, fixed: real Watch and Listen settings, a calm focus ring and
    disabled button on Watch, tidy Movies filters at phone and tablet widths, a backdrop only when
    it fits, phone Now Playing over everything, and a scrim behind the phone EPUB contents."""
    api = ctx["api"]
    wait_until(lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == FILM), None),
               60, "the film")
    wait_until(lambda: listen_item(api, "track", LONG_ALBUM["title"]), 60, "the song")
    bctx, page, _ = sign_in(ctx, "audit")

    # Settings: Watch and Listen pages that save the account's playback preferences; no Read page.
    before = api("GET", "/api/v1/me/preferences/playback")
    try:
        go(page, "settings", "watch")
        page.get_by_test_id("settings-watch").wait_for(timeout=5_000)
        assert page.get_by_test_id("settings-sub-read").count() == 0, "Settings still has a Read page"
        assert page.get_by_test_id("settings-playback-engine").count() == 0, "a browser has no player engine to pick"
        page.get_by_test_id("settings-auto-skip-intro").click()
        wait_until(lambda: api("GET", "/api/v1/me/preferences/playback")["auto_skip_intro"] != before["auto_skip_intro"],
                   10, "Skip intros to save")
        shot_at(page, "settings-watch", (("desktop", 1280, 900), *PHONE_SIZE))
        go(page, "settings", "listen")
        page.get_by_test_id("settings-listen").wait_for(timeout=5_000)
        page.get_by_test_id("settings-normalization-album").click()
        wait_until(lambda: api("GET", "/api/v1/me/preferences/playback")["normalization"] == "album", 10,
                   "album normalization to save")
        page.reload(wait_until="networkidle")
        page.get_by_test_id("settings-listen").wait_for(timeout=15_000)
        selected = page.get_by_test_id("settings-normalization-album")
        assert selected.get_attribute("aria-checked") == "true", selected.evaluate("e => e.outerHTML")
        shot_at(page, "settings-listen", (("desktop", 1280, 900), *PHONE_SIZE))
        print("  Settings > Watch saves Skip intros and Settings > Listen saves album normalization; no Read page")
    finally:
        api("PUT", "/api/v1/me/preferences/playback", before)

    # Watch: focus rings in a neutral tone instead of the red accent; disabled buttons look disabled.
    go(page, "watch", "home")
    page.get_by_test_id("join-watch-party-open").click()
    invite = page.get_by_test_id("join-watch-party-input")
    invite.focus()
    ring = invite.evaluate("i => getComputedStyle(i).getPropertyValue('--tw-ring-color')")
    assert ring and not same_color(page, ring, "var(--accent)"), f"Watch's focus ring is its red accent: {ring}"
    join = page.get_by_test_id("join-watch-party-btn")
    assert join.is_disabled()
    look = join.evaluate("b => ({ opacity: getComputedStyle(b).opacity, bg: getComputedStyle(b).backgroundColor })")
    assert look["opacity"] == "1" and same_color(page, look["bg"], "var(--color-muted)"), look
    shot_at(page, "join-party", (("desktop", 1280, 900), *PHONE_SIZE))
    page.keyboard.press("Escape")
    go(page, "listen")
    # (What `ring-ring` resolves to; Listen keeps its accent.)
    assert same_color(page, "var(--accent-ring, var(--accent))", "var(--accent)"), "Listen's focus ring should be its accent"
    print("  Watch's focus ring isn't its red accent, and the disabled Join button is muted at full opacity")

    # Movies at phone and tablet widths: the heading on its own row, the filters under it, and the
    # sort select with its direction button together.
    go(page, "watch", "movies")
    page.get_by_test_id("movies-grid").wait_for(timeout=10_000)
    assert not page.get_by_test_id("watch-continue").count()
    assert not page.get_by_test_id("collections-row").count()
    for width, height in ((320, 568), (390, 844), (820, 1180), (1280, 900)):
        page.set_viewport_size({"width": width, "height": height})
        page.wait_for_timeout(300)
        heading = page.get_by_test_id("movies-all").locator("h2").bounding_box()
        filters = page.get_by_test_id("movies-filters").bounding_box()
        sort = page.get_by_test_id("movies-sort").bounding_box()
        order = page.get_by_test_id("movies-order").bounding_box()
        assert abs((sort["y"] + sort["height"] / 2) - (order["y"] + order["height"] / 2)) < 4 and order["x"] > sort["x"], (width, sort, order)
        if width < 1024:
            assert filters["y"] >= heading["y"] + heading["height"] - 1, (width, heading, filters)
    page.set_viewport_size({"width": 1400, "height": 900})
    shot_at(page, "movies-filters", (*PHONE_SIZE, ("tablet", 820, 1180)))
    print("  Movies: filters under the heading at phone and tablet widths, sort and direction on one row")

    # A film's page: a square still doesn't stretch across the hero (the cover hero instead); a wide
    # one does.
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("movie-page").wait_for(timeout=10_000)
    editor = page.get_by_test_id("metadata-editor")
    for name, picture, fits in (("square.png", PNG, False), ("wide.png", wide_png(), True)):
        page.get_by_test_id("title-menu").click()
        page.get_by_test_id("title-menu-edit").click()
        editor.wait_for(timeout=5_000)
        page.get_by_test_id("artwork-file-backdrop").set_input_files(
            files=[{"name": name, "mimeType": "image/png", "buffer": picture}])
        page.get_by_test_id("artwork-backdrop").get_by_text("Chosen").wait_for(timeout=10_000)
        page.get_by_test_id("metadata-editor-save").click()
        editor.wait_for(state="detached", timeout=15_000)
        if fits:
            page.wait_for_function(
                """() => { const img = document.querySelector('[data-testid="detail-backdrop"]');
                           return img && img.complete && getComputedStyle(img).opacity === '1'; }""", timeout=10_000)
        else:
            page.get_by_test_id("detail-cover").wait_for(timeout=10_000)
            assert page.get_by_test_id("detail-backdrop").count() == 0, "a square backdrop is still stretched"
        # The new artwork recolors the page. The window resizing mid-fade (a phone turning) crashed
        # Chromium's renderer while the fade was a CSS transition on :root.
        page.screenshot()
        page.set_viewport_size({"width": 1600, "height": 1000})
        page.wait_for_timeout(500)
        page.screenshot()
        page.set_viewport_size({"width": 1400, "height": 900})
        if not fits:
            shot_at(page, "detail-square-backdrop", (("wide", 1920, 1080),))
    shot_at(page, "detail-wide-backdrop", (("wide", 1920, 1080), *PHONE_SIZE))
    print("  a 400x400 backdrop gives the cover hero; a 1920x1080 one fades in across the hero")

    # Phone Now Playing: over the whole screen, with no audio bar or page under it, and a way out.
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-albums").click()
    page.get_by_test_id(f"audio-card-{LONG_ALBUM['album']}").click(position={"x": 12, "y": 12})
    page.get_by_test_id("album-page").wait_for(timeout=10_000)
    # The page fades to the album's color, and the bar that play brings up to the song's: the window
    # resizing during either fade must not crash the tab (it did while they were CSS transitions).
    for width in (1200, 1400):
        page.set_viewport_size({"width": width, "height": 900})
        page.screenshot()
    page.get_by_test_id("detail-play-btn").click()
    for width in (1200, 1400):
        page.set_viewport_size({"width": width, "height": 900})
        page.screenshot()
    play_until(page, "prism-audio-element", 1)
    page.set_viewport_size({"width": 390, "height": 844})
    page.get_by_test_id("mini-player-expand").click()
    sheet = page.locator('[data-testid="mini-player"][data-expanded="true"]')
    sheet.wait_for(timeout=5_000)
    box = sheet.bounding_box()
    assert box["x"] == 0 and box["y"] == 0 and box["width"] == 390 and box["height"] == 844, box
    assert page.get_by_test_id("mini-player-scrub").count() == 0, "the audio bar is still under Now Playing"
    assert page.get_by_test_id("now-playing-scrub").is_visible()
    hit = page.evaluate("() => document.elementFromPoint(195, 600)?.closest('[data-testid=\"mini-player\"]') !== null")
    assert hit, "something sits over phone Now Playing"
    shot_at(page, "now-playing-full", PHONE_SIZE)
    page.get_by_test_id("now-playing-collapse").click()
    sheet.wait_for(state="detached", timeout=5_000)
    page.get_by_test_id("mini-player-scrub").wait_for(timeout=5_000)
    page.get_by_test_id("mini-player-toggle").click()
    print("  phone Now Playing covers the screen (no audio bar under it) and its chevron closes it")

    # Phone EPUB contents: a scrim over the page, and a tap on it closes the panel.
    page.set_viewport_size({"width": 1400, "height": 900})
    go(page, "read", "library")
    page.get_by_test_id(f"book-card-{PAPER_BOOK}").first.click()
    viewport = '[data-testid="epub-content-viewport"]'
    page.wait_for_function(f"() => document.querySelector('{viewport}')?.innerText.includes('Chapter')", timeout=15_000)
    page.get_by_test_id("epub-toc-btn").click()
    assert not page.get_by_test_id("epub-panel-scrim").is_visible(), "the scrim is for phones"
    page.get_by_test_id("epub-toc-btn").click()
    page.set_viewport_size({"width": 390, "height": 844})
    page.get_by_test_id("epub-toc-btn").click()
    scrim = page.get_by_test_id("epub-panel-scrim")
    scrim.wait_for(timeout=5_000)
    shot_at(page, "epub-contents", PHONE_SIZE)
    scrim.click(position={"x": 380, "y": 420})
    scrim.wait_for(state="detached", timeout=5_000)
    page.get_by_test_id("close-epub-btn").click()
    page.set_viewport_size({"width": 1400, "height": 900})
    print("  phone EPUB contents sit over a scrim; tapping it closes them")
    bctx.close()


SETUP_ALBUM = {"artist": "Northern Shore", "album": "Low Tide", "title": "Grey Water"}
SETUP_JUNK = (".DS_Store", "Thumbs.db", "readme.txt", "Videos/clip_0002.webm.part",
              "Music/Northern Shore/Low Tide/rip.log", "Music/Northern Shore/Low Tide/Low Tide.m3u")


def make_setup_media(root: Path):
    """What the owner points first-run setup at: an album of two tagged songs, a book, a clip no
    catalog will name, and the junk a real folder carries."""
    album = root / "Music" / SETUP_ALBUM["artist"] / SETUP_ALBUM["album"]
    audio(album / "01 Grey Water.mp3", 5, 310, tags={**SETUP_ALBUM, "track": "1"})
    audio(album / "02 Salt Air.mp3", 5, 330, tags={**SETUP_ALBUM, "title": "Salt Air", "track": "2"})
    make_epub(root / "Books" / "Field Notes.epub", "Field Notes", None, [
        ("Shore", "Notes from the shore."), ("Hills", "Notes from the hills."),
    ])
    webm(root / "Videos" / "clip_0001.webm", 3, 350)
    for junk in SETUP_JUNK:
        path = root / junk
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"not media\n")


def start_worker(base_env, data_dir: Path, log_path: Path, *worker_args, port=None):
    """A prism-worker on a free port with a data dir of its own; returns (process, log, base URL)."""
    port = port or pick_free_port()
    env = {**base_env, "PRISM_BIND_ADDR": f"127.0.0.1:{port}"}
    log_fh = open(log_path, "wb")
    proc = subprocess.Popen([str(WORKER_BIN), "--data-dir", str(data_dir), *worker_args], env=env, stdout=log_fh, stderr=subprocess.STDOUT)
    base = f"http://127.0.0.1:{port}"
    # A new data directory runs initdb and every migration first.
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline and proc.poll() is None:
        try:
            with urllib.request.urlopen(f"{base}/api/v1/info", timeout=2) as r:
                if r.status == 200:
                    return proc, log_fh, base
        except Exception:
            time.sleep(0.25)
    stop_worker(proc, log_fh)
    raise RuntimeError(f"prism-worker failed to start; log tail:\n{log_path.read_bytes()[-4000:].decode(errors='replace')}")


def stop_worker(proc, log_fh):
    proc.send_signal(signal.SIGTERM)
    try:
        proc.wait(timeout=60)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
    log_fh.close()


def section_first_run_setup(ctx):
    """An empty worker: the owner goes from creating the account through setup (a TMDB key, a
    library on a folder, the first scan's progress) into the app. "Set up later" puts it off on
    that browser; another browser gets it again while the server has no libraries."""
    tmp = ctx["tmp"]
    media = tmp / "setup-media"
    make_setup_media(media)
    proc, log_fh, base = start_worker(ctx["worker_env"], tmp / "setup-worker-data", tmp / "setup-worker.log")
    try:
        def browser(label):
            bctx = ctx["browser"].new_context(viewport={"width": 1280, "height": 900})
            page = bctx.new_page()
            page.on("console", lambda m: print(f"[{label}:{m.type}] {browser_message(m.text)}") if m.type == "error" else None)
            page.on("pageerror", lambda e: ctx["page_errors"].append(f"{label}: {browser_message(e)}"))
            page.on("crash", lambda _: print(f"[{label}] THE PAGE CRASHED", flush=True))
            page.goto(base, wait_until="networkidle")
            return bctx, page

        # The account is created on the auth screen; setup stands in for the app.
        first, page = browser("setup-later")
        page.get_by_test_id("auth-username").fill("owner")
        page.get_by_test_id("auth-display-name").fill("Owner")
        page.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
        page.get_by_test_id("auth-submit").click()
        setup = page.get_by_test_id("first-run-setup")
        setup.wait_for(timeout=15_000)
        assert setup.get_attribute("data-step") == "metadata"
        assert page.get_by_test_id("desktop-sidebar").count() == 0, "the app shows behind setup"
        page.get_by_test_id("setup-skip").click()
        page.get_by_test_id("desktop-sidebar").wait_for(timeout=10_000)
        page.reload(wait_until="networkidle")
        page.get_by_test_id("desktop-sidebar").wait_for(timeout=15_000)
        page.wait_for_timeout(1_000)
        assert setup.count() == 0, "setup came back after Set up later"
        first.close()
        print("  setup follows the new account; Set up later opens the app and stays put off after a reload")

        # Another browser, same empty server: setup again, this time all the way through.
        second, page = browser("setup")
        page.get_by_test_id("auth-username").fill("owner")
        page.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
        page.get_by_test_id("auth-submit").click()
        page.locator('[data-testid="first-run-setup"][data-step="metadata"]').wait_for(timeout=15_000)
        save = page.get_by_test_id("setup-tmdb-save")
        assert save.is_disabled(), "Save is enabled with no key"
        shot_at(page, "setup-metadata")
        page.get_by_test_id("setup-tmdb-key").fill("e2e-tmdb-key")
        save.click()
        page.locator('[data-testid="first-run-setup"][data-step="media"]').wait_for(timeout=10_000)
        api = Api(base)
        api.token = session_token(page)
        assert api("GET", "/api/v1/admin/settings/providers")["tmdb_configured"] is True
        print("  the TMDB key saved from the first step")

        add = page.get_by_test_id("setup-add-library")
        assert add.is_disabled(), "Add library is enabled with no folder"
        page.get_by_test_id("setup-library-name").fill("Home Media")
        page.get_by_test_id("admin-source-kind-folder").click()
        page.get_by_test_id("admin-source-root").fill(str(media))
        shot_at(page, "setup-media")
        add.click()
        page.get_by_test_id("setup-scan").wait_for(timeout=15_000)
        page.locator('[data-testid="setup-scan"][data-done="true"]').wait_for(timeout=120_000)
        counts = {k: page.get_by_test_id(f"setup-{k}").inner_text() for k in ("files", "title-count", "pending")}
        summary = page.get_by_test_id("setup-titles").inner_text()
        print(f"  first scan: {counts}, '{summary}'")
        # The album, its two songs and the book; the clip no catalog knows waits for a look, and the
        # junk is neither a title nor Pending.
        assert counts["title-count"] == "4", counts
        assert counts["pending"] == "1", counts
        assert int(counts["files"]) >= 4, counts
        for part in ("1 album", "2 songs", "1 book"):
            assert part in summary, summary
        libraries = api("GET", "/api/v1/libraries")
        assert [lib["name"] for lib in libraries] == ["Home Media"], libraries
        shot_at(page, "setup-scan-done")

        page.get_by_test_id("setup-done").click()
        page.get_by_test_id("desktop-sidebar").wait_for(timeout=10_000)
        assert where(page)[0] == "watch", where(page)
        page.reload(wait_until="networkidle")
        page.get_by_test_id("desktop-sidebar").wait_for(timeout=15_000)
        page.wait_for_timeout(1_000)
        assert page.get_by_test_id("first-run-setup").count() == 0, "setup came back after Open Prism"
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-albums").click()
        page.get_by_test_id(f"audio-card-{SETUP_ALBUM['album']}").first.wait_for(timeout=10_000)
        second.close()
        print("  Open Prism lands on Watch, setup doesn't come back, and the album is in Listen")
    finally:
        stop_worker(proc, log_fh)



SECTIONS = [
    ("live_sync", section_live_sync),
    ("offline_replay", section_offline_replay),
    ("episode_names", section_episode_names),
    ("extras_missing", section_extras_missing),
    ("listen_metadata", section_listen_metadata),
    ("review_tools", section_review_tools),
    ("resume_on_launch", section_resume_on_launch),
    ("link_renewal", section_link_renewal),
    ("scrubbing", section_scrubbing),
    ("audit_fixes", section_audit_fixes),
    ("first_run_setup", section_first_run_setup),
]


def main():
    if not WORKER_BIN.exists():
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
        env = os.environ.copy()
        for svc in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "DEEZER", "AUDIBLE"):
            env[f"PRISM_{svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        env["PRISM_TVMAZE_API_BASE_URL"] = f"http://127.0.0.1:{tvmaze.server_address[1]}"
        listen_base = f"http://127.0.0.1:{listen.server_address[1]}"
        for svc in ("AUDNEXUS", "ITUNES", "LRCLIB"):
            env[f"PRISM_{svc}_API_BASE_URL"] = f"{listen_base}/{svc.lower()}"
        env["PRISM_PLAYBACK_LINK_TTL_SECS"] = str(LINK_TTL_SECS)
        env.pop("PRISM_TMDB_API_KEY", None)
        env.pop("PRISM_ACOUSTID_API_KEY", None)
        worker_proc, log_fh, base = start_worker(env, data_dir, worker_log)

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
            browser = p.chromium.launch(headless=True, args=["--disable-audio-output"])
            ctx = {
                "base": base, "api": api, "browser": browser, "tmp": tmp_dir, "library": library,
                "media_dir": media_dir, "page_errors": page_errors, "worker_env": env,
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
            stop_worker(worker_proc, log_fh)
        if not ok and worker_log.exists():
            print("[debug] worker log tail:\n" + worker_log.read_bytes()[-6000:].decode(errors="replace"))
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 6 E2E worker and temp files cleaned up")


if __name__ == "__main__":
    main()
