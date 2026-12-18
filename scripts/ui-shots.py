#!/usr/bin/env python3
"""Headless screenshots of every Prism mode/section and the main dialogs, at phone and desktop sizes.

Starts a scratch worker (target/debug/prism-worker) on a free port with a throwaway data dir, a
mock TMDB that identifies whatever it is asked about (with generated poster art), and the
synthetic fixtures from tests/fixtures/generate_fixtures.sh. Nothing is written to the repo.

    python3 scripts/ui-shots.py OUT_DIR [--only phone,tablet,desktop,wide] [--scheme light|dark]
                                [--keep] [--extra DIR ...]

Without --only it shoots phone and desktop. --scheme sets the browser's color scheme, which the
app follows while its theme is System (the default).

--extra adds a folder of real media as a second source in the same library (e.g. an APFS clone of a
personal media folder: `cp -c`). It is scanned and identified like any source; nothing in it is
modified. Never point it at iCloud placeholders; reading one downloads it.

Needs: ffmpeg, Playwright for Python (chromium), Pillow (optional; flat posters without it).
"""

from __future__ import annotations

import argparse
import colorsys
import hashlib
import http.server
import io
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

from playwright.sync_api import sync_playwright

REPO = Path(__file__).resolve().parents[1]
VIEWPORTS = {
    "phone": {"viewport": {"width": 390, "height": 844}, "device_scale_factor": 2, "is_mobile": True, "has_touch": True},
    "tablet": {"viewport": {"width": 820, "height": 1180}, "device_scale_factor": 2, "is_mobile": True, "has_touch": True},
    "desktop": {"viewport": {"width": 1280, "height": 800}, "device_scale_factor": 1},
    "wide": {"viewport": {"width": 1920, "height": 1080}, "device_scale_factor": 1},
}
DEFAULT_VIEWPORTS = ("phone", "desktop")
SECTIONS = {
    "watch": ["home", "movies", "shows", "podcasts"],
    "listen": ["music", "playlists", "queue"],
    "read": ["library", "progress"],
    "settings": ["general", "watch", "import"],
    "admin": ["dashboard", "settings", "libraries", "users"],
}
# (mode, section, button test id, dialog label) opened after the section screenshot.
DIALOGS = [
    ("watch", "home", "join-watch-party-open", "join-party"),
    ("listen", "music", "listen-stats-open", "stats"),
    ("listen", "playlists", "new-playlist-btn", "new-playlist"),
    ("read", "library", "new-shelf-open", "new-shelf"),
    ("read", "progress", "goal-add-btn", "add-goal"),
    ("admin", "settings", "admin-edit-tmdb", "tmdb"),
    ("admin", "settings", "acoustid-edit-btn", "acoustid"),
    ("admin", "libraries", "admin-add-library", "new-library"),
    ("admin", "users", "admin-add-user", "add-user"),
]


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def poster_png(key: str, size=(300, 450)) -> bytes:
    """A gradient poster whose colors come from the title, so cards are distinguishable."""
    h = int(hashlib.sha1(key.encode()).hexdigest()[:8], 16)
    hue = (h % 360) / 360
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        img_bytes = bytes.fromhex(
            "89504e470d0a1a0a0000000d4948445200000001000000010806000000"
            "1f15c4890000000d49444154789c6360f8cf00000301010018dd8db00000000049454e44ae426082"
        )
        return img_bytes
    w, hgt = size
    img = Image.new("RGB", size)
    draw = ImageDraw.Draw(img)
    top = colorsys.hsv_to_rgb(hue, 0.65, 0.85)
    bottom = colorsys.hsv_to_rgb((hue + 0.12) % 1, 0.8, 0.25)
    for y in range(hgt):
        t = y / hgt
        c = tuple(int(255 * (a * (1 - t) + b * t)) for a, b in zip(top, bottom))
        draw.line([(0, y), (w, y)], fill=c)
    draw.ellipse([w * 0.2, hgt * 0.18, w * 0.8, hgt * 0.58], outline=(255, 255, 255), width=4)
    buf = io.BytesIO()
    img.save(buf, "PNG")
    return buf.getvalue()


def start_mock_tmdb(port: int):
    """Answers any movie/TV search with one confident match named after the query. MusicBrainz
    offers a three-minute "Night Drive" when asked for it (a suggestion, never applied to the
    two-second test file) and nothing else; OpenLibrary finds nothing. No test run reaches a real service."""
    base = f"http://127.0.0.1:{port}"
    titles: dict[str, str] = {}

    def ident(title: str) -> int:
        n = int(hashlib.sha1(title.encode()).hexdigest()[:6], 16)
        titles[str(n)] = title
        return n

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def _send(self, body: bytes, ctype: str):
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _json(self, obj):
            self._send(json.dumps(obj).encode(), "application/json")

        def do_GET(self):
            url = urllib.parse.urlparse(self.path)
            q = urllib.parse.parse_qs(url.query).get("query", [""])[0].strip().title()
            parts = url.path.strip("/").split("/")
            if parts[0] == "img":
                return self._send(poster_png(parts[-1]), "image/png")
            if url.path == "/ws/2/recording" and "night drive" not in q.lower():
                return self._json({"recordings": []})
            if url.path == "/ws/2/recording":
                return self._json({"recordings": [{
                    "id": "shots-night-drive", "title": "Night Drive", "length": 180000, "score": 100,
                    "artist-credit": [{"name": "Lofi Fox", "joinphrase": ""}],
                    "releases": [{"id": "shots-rel", "title": "Late Hours", "date": "2021-06-04"}],
                }]})
            if url.path == "/search.json":
                return self._json({"docs": [], "numFound": 0})
            if url.path == "/search/movie" and q:
                n = ident(q)
                return self._json({"results": [{
                    "id": n, "title": q, "overview": f"{q}.", "release_date": "2008-04-10",
                    "poster_path": f"{base}/img/{n}-p.png", "backdrop_path": f"{base}/img/{n}-b.png", "popularity": 50.0,
                }]})
            if url.path == "/search/tv" and q:
                n = ident(q)
                return self._json({"results": [{
                    "id": n, "name": q, "overview": f"{q}.", "first_air_date": "1954-10-18",
                    "poster_path": f"{base}/img/{n}-p.png", "backdrop_path": f"{base}/img/{n}-b.png", "popularity": 30.0,
                }]})
            if parts[0] == "movie" and len(parts) == 2:
                t = titles.get(parts[1], "Untitled")
                return self._json({
                    "id": int(parts[1]), "title": t, "original_title": t, "overview": f"{t}.",
                    "release_date": "2008-04-10", "runtime": 96, "vote_average": 7.4, "tagline": "",
                    "poster_path": f"{base}/img/{parts[1]}-p.png", "backdrop_path": f"{base}/img/{parts[1]}-b.png",
                    "genres": [{"name": "Drama"}],
                })
            if parts[0] == "tv" and "season" in parts:
                return self._json({
                    "id": 9001, "name": "Pilot", "overview": "", "air_date": "1954-10-18", "season_number": 1,
                    "episode_number": 1, "runtime": 27, "still_path": f"{base}/img/{parts[1]}-s.png",
                })
            if parts[0] == "tv" and len(parts) == 2:
                t = titles.get(parts[1], "Untitled")
                return self._json({
                    "id": int(parts[1]), "name": t, "original_name": t, "overview": f"{t}.",
                    "first_air_date": "1954-10-18", "vote_average": 7.8, "status": "Ended",
                    "poster_path": f"{base}/img/{parts[1]}-p.png", "backdrop_path": f"{base}/img/{parts[1]}-b.png",
                    "genres": [{"name": "Mystery"}],
                })
            self.send_response(404)
            self.end_headers()

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


class Api:
    def __init__(self, base: str):
        self.base = base
        self.token: str | None = None

    def __call__(self, method: str, path: str, body=None):
        req = urllib.request.Request(f"{self.base}{path}", method=method, headers={"content-type": "application/json"},
                                     data=None if body is None else json.dumps(body).encode())
        if self.token:
            req.add_header("authorization", f"Bearer {self.token}")
        with urllib.request.urlopen(req, timeout=30) as r:
            raw = r.read()
            return json.loads(raw) if raw else None


def add_source(api: Api, name: str, root: Path) -> dict:
    return api("POST", "/api/v1/admin/sources", {
        "name": name, "driver_kind": "local_fs", "storage_connection_id": None, "encrypt_s3": False,
        "s3_filename_mode": "object_id", "root_path_or_prefix": str(root), "access_mode": "read_write", "watch_enabled": False,
    })


def seed(api: Api, media: Path, extra: list[Path]) -> dict:
    auth = api("POST", "/api/v1/auth/bootstrap", {"username": "admin", "password": "prism-shots-123", "display_name": "Admin"})
    api.token = auth["access_token"]
    api("PUT", "/api/v1/admin/settings/providers", {"tmdb_configured": True, "tmdb_api_key": "shots"})
    src = add_source(api, "Media", media)
    extras = [add_source(api, path.name, path) for path in extra]
    api("POST", "/api/v1/admin/libraries", {
        "name": "Everything", "content_type": "mixed", "description": None, "default_upload_source_id": src["id"],
        "default_upload_subpath": None,
        "sources": [{"source_id": s["id"], "priority": i, "include_globs": [], "exclude_globs": [], "allow_uploads": i == 0}
                    for i, s in enumerate([src, *extras])],
    })
    deadline = time.time() + 60
    while time.time() < deadline:
        home = api("GET", "/api/v1/watch/home")
        if home.get("recent_movies") and home.get("recent_shows"):
            break
        time.sleep(1)
    tracks = []
    deadline = time.time() + 60
    while time.time() < deadline and not tracks:
        tracks = api("GET", "/api/v1/listen/home").get("recent_tracks") or []
        time.sleep(0 if tracks else 1)
    api("POST", "/api/v1/playlists", {
        "name": "Road Trip", "kind": "manual", "description": None, "visibility": "private",
        "smart_rules": None, "smart_sort": None, "smart_limit": None, "item_ids": [t["id"] for t in tracks[:6]],
    })
    if not tracks:
        print("warning: no tracks indexed in time; the Road Trip playlist is empty", file=sys.stderr)
    deadline = time.time() + 60
    while time.time() < deadline and not any(p.get("top_suggestion") for p in api("GET", "/api/v1/pending")):
        time.sleep(1)
    api("POST", "/api/v1/bookshelves", {"name": "Favorites", "description": None})
    api("POST", "/api/v1/me/profiles", {"name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG",
                                        "allow_unrated": False, "max_bitrate_bps": None, "pin": "1234"})
    api("PUT", "/api/v1/me/reading-goals", {"metric": "books", "period": "year", "target": 12})
    return auth


def session_script(base: str, auth: dict) -> str:
    session = {"serverUrl": base, "accessToken": auth["access_token"], "refreshToken": auth["refresh_token"],
               "workerId": None, "user": auth["user"]}
    # Each viewport starts where the app starts, not where the last one left a player or book open.
    return (f"localStorage.setItem('prism_session_v1', {json.dumps(json.dumps(session))});"
            " localStorage.setItem('prism_resume_on_launch', 'off');")


def go(page, mode: str, section: str):
    # On phones a detail page's back button stands where the mode menu is; leave the page first.
    while page.get_by_test_id("detail-back").is_visible():
        page.get_by_test_id("detail-back").click()
        page.wait_for_timeout(100)
    mobile = page.get_by_test_id("mode-switch").is_visible()
    if mobile:
        page.get_by_test_id("mode-switch").click()
    page.get_by_test_id(f"nav-{mode}").click()
    if mobile or page.get_by_test_id(f"nav-{mode}").get_attribute("data-section") != section:
        page.get_by_test_id(f"{mode}-sub-{section}").click()
    page.wait_for_load_state("networkidle")
    page.wait_for_timeout(700)  # accent crossfade + enter animations


# Views reached by clicking into a section: (mode, section, click test id, wait test id, label,
# dialogs opened from that view as (button test id, label)). Back is the browser's own section tab.
DRILLS = [
    ("listen", "playlists", "playlist-card-Road Trip", "playlist-detail", "playlist-detail", [("playlist-share-open", "share-playlist")]),
    ("read", "library", "shelf-chip-Favorites", "shelf-empty", "shelf", [("delete-shelf-btn", "delete-shelf")]),
]

# Detail pages opened from a card: (mode, section, card test id, page test id, label). Each is shot
# at rest and scrolled, then left with the header's back button.
DETAILS = [
    ("watch", "movies", "media-card-Big Buck Bunny", "movie-page", "movie"),
    ("watch", "shows", "media-card-Sherlock Holmes", "show-page", "show"),
    ("listen", "music", "audio-card-Piano Sonatas", "album-page", "album"),
    ("listen", "music", "artist-card-Ludwig van Beethoven", "artist-page", "artist"),
    ("admin", "libraries", "library-card-Everything", "library-page", "library"),
    ("admin", "users", "user-row-admin", "user-page", "user"),
]

# Sections also captured scrolled down (content under the header, and on phones under the bottom
# tab bar) and scrolled to the end (nothing under the bottom bar, so its taper stays inside it).
SCROLLED = {("watch", "home"), ("listen", "music")}

# Pending: open Identify on an unidentified file and run its prefilled search.
IDENTIFY = [("settings", "import", "pending-identify-mystery_clip_01.mp4", "identify")]
# Upload: stage these files (relative to the seeded media) to show the queue.
UPLOAD_FILES = ["Unsorted/mystery_clip_01.mp4", "Music/Public Domain/01 - Test Tone.mp3"]


def open_dialog(page, button: str, path: Path):
    page.get_by_test_id(button).click()
    page.locator('[role="dialog"]').wait_for(timeout=5000)
    page.wait_for_timeout(300)
    page.screenshot(path=str(path))
    page.keyboard.press("Escape")
    page.locator('[role="dialog"]').wait_for(state="detached", timeout=5000)


def shoot_player(page, name: str, out: Path):
    """The mini player and the now-playing sheet: a track with synced lyrics, an audiobook with chapters."""
    go(page, "listen", "music")
    # Recent tracks are capped, so reach the track through its album (works with --extra music too).
    page.get_by_test_id("audio-card-Piano Sonatas").click(position={"x": 12, "y": 12})
    page.get_by_test_id("album-track-Moonlight Sonata").click()
    page.get_by_test_id("mini-player").wait_for(timeout=8000)
    page.wait_for_timeout(500)
    page.screenshot(path=str(out / f"{name}-listen-mini-player.png"))
    # Tracks under the mini bar: its taper reaches above it.
    page.mouse.wheel(0, 400)
    page.wait_for_timeout(500)
    page.screenshot(path=str(out / f"{name}-listen-mini-player-scrolled.png"))
    page.evaluate("window.scrollTo(0, 0)")
    page.wait_for_timeout(350)
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("synced-lyrics-panel").wait_for(timeout=8000)
    page.wait_for_timeout(500)
    page.screenshot(path=str(out / f"{name}-listen-now-playing-track.png"))
    close_now_playing(page)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-audiobooks").click()
    page.get_by_test_id("audio-card-The Time Machine").click(position={"x": 12, "y": 12})
    page.get_by_test_id("play-audiobook-btn").click()
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-chapters").wait_for(timeout=8000)
    page.wait_for_timeout(500)
    page.screenshot(path=str(out / f"{name}-listen-now-playing-audiobook.png"))
    # Phones show Now Playing full-screen, with its own play button and a close button at the top.
    if page.get_by_test_id("now-playing-collapse").count():
        page.get_by_test_id("now-playing-toggle").click()
    else:
        page.get_by_test_id("mini-player-toggle").click()
    close_now_playing(page)
    page.get_by_test_id("now-playing-sheet").wait_for(state="detached", timeout=5000)


def close_now_playing(page):
    """Phones close the full-screen Now Playing from its top; wider screens from the bar."""
    if page.get_by_test_id("now-playing-collapse").count():
        page.get_by_test_id("now-playing-collapse").click()
    else:
        page.get_by_test_id("mini-player-expand").click()


def shoot_readers(page, name: str, out: Path):
    """The EPUB reader (page, contents, notes, appearance) and the PDF reader."""
    go(page, "read", "library")
    page.get_by_test_id("book-card-A Tale of Prism").last.click()
    page.wait_for_function(
        "() => (document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText || '').length > 40", timeout=10_000)
    page.wait_for_timeout(400)
    page.screenshot(path=str(out / f"{name}-read-epub.png"))
    page.get_by_test_id("epub-toc-btn").click()
    page.wait_for_timeout(300)
    page.screenshot(path=str(out / f"{name}-read-epub-contents.png"))
    page.get_by_test_id("epub-toc-btn").click()
    page.get_by_test_id("epub-annotations-btn").click()
    page.get_by_test_id("annotations-panel").wait_for(timeout=5000)
    page.wait_for_timeout(300)
    page.screenshot(path=str(out / f"{name}-read-epub-notes.png"))
    page.get_by_test_id("epub-annotations-btn").click()
    page.get_by_test_id("epub-typography-btn").click()
    page.wait_for_timeout(300)
    page.screenshot(path=str(out / f"{name}-read-epub-appearance.png"))
    page.get_by_test_id("close-epub-btn").click()
    page.get_by_test_id("book-card-Prism Sample Guide").last.click()
    page.get_by_test_id("pdf-page-indicator").wait_for(timeout=10_000)
    page.wait_for_timeout(800)
    page.screenshot(path=str(out / f"{name}-read-pdf.png"))
    page.get_by_test_id("close-pdf-btn").click()


def card_details(cards: list[str]) -> list[tuple[str, str, str, str, str]]:
    """`mode/section/Title` → a DETAILS entry that opens that card's page (label from the title)."""
    out = []
    for spec in cards:
        mode, section, title = spec.split("/", 2)
        slug = "".join(c if c.isalnum() else "-" for c in title.lower()).strip("-")
        out.append((mode, section, f"audio-card-{title}", "detail-title", f"card-{slug}"))
    return out


def shoot_identify(page, button: str, path: Path):
    page.get_by_test_id(button).click()
    page.locator('[role="dialog"]').wait_for(timeout=5000)
    page.get_by_test_id("identify-search-btn").click()
    page.locator('[data-testid^="identify-result-"]').first.wait_for(timeout=10000)
    page.wait_for_timeout(400)
    page.screenshot(path=str(path))
    page.keyboard.press("Escape")
    page.locator('[role="dialog"]').wait_for(state="detached", timeout=5000)


def shoot_upload_queue(page, media: Path, path: Path):
    page.get_by_test_id("import-file-input").set_input_files([str(media / f) for f in UPLOAD_FILES])
    page.locator('[data-testid^="import-row-"]').nth(len(UPLOAD_FILES) - 1).wait_for(timeout=10000)
    page.wait_for_timeout(1200)  # pre-upload identification
    page.screenshot(path=str(path))


def shoot(base: str, auth: dict, out: Path, only: list[str], scheme: str, media: Path,
          extra_details: list | None = None):
    extra_details = extra_details or []
    errors: list[str] = []
    with sync_playwright() as p:
        browser = p.chromium.launch(headless=True)
        for name in only:
            opts = {**VIEWPORTS[name], "color_scheme": scheme}
            ctx = browser.new_context(**opts)
            ctx.add_init_script(session_script(base, auth))
            page = ctx.new_page()
            page.on("pageerror", lambda e, n=name: errors.append(f"{n}: {e}"))
            page.goto(base, wait_until="networkidle")
            if page.get_by_test_id("mode-switch").is_visible():
                page.get_by_test_id("mode-switch").click()
            page.wait_for_timeout(250)
            page.screenshot(path=str(out / f"{name}-mode-menu.png"))
            page.keyboard.press("Escape")
            for mode, sections in SECTIONS.items():
                for section in sections:
                    go(page, mode, section)
                    page.screenshot(path=str(out / f"{name}-{mode}-{section}.png"))
                    if (mode, section) in SCROLLED:
                        # Content under the header (its progressive blur tail).
                        page.mouse.wheel(0, 320)
                        page.wait_for_timeout(500)
                        page.screenshot(path=str(out / f"{name}-{mode}-{section}-scrolled.png"))
                        page.evaluate("window.scrollTo(0, document.documentElement.scrollHeight)")
                        page.wait_for_timeout(500)
                        page.screenshot(path=str(out / f"{name}-{mode}-{section}-end.png"))
                        page.evaluate("window.scrollTo(0, 0)")
                        page.wait_for_timeout(350)
                    for d_mode, d_section, button, label in DIALOGS:
                        if (d_mode, d_section) != (mode, section):
                            continue
                        open_dialog(page, button, out / f"{name}-dialog-{label}.png")
                    for d_mode, d_section, button, label in IDENTIFY:
                        if (d_mode, d_section) == (mode, section):
                            shoot_identify(page, button, out / f"{name}-dialog-{label}.png")
                    if (mode, section) == ("settings", "import"):
                        shoot_upload_queue(page, media, out / f"{name}-import-upload-queue.png")
                    for d_mode, d_section, card, wait, label in [*DETAILS, *extra_details]:
                        if (d_mode, d_section) != (mode, section):
                            continue
                        page.get_by_test_id(card).click(position={"x": 12, "y": 12})
                        page.get_by_test_id(wait).wait_for(timeout=5000)
                        page.wait_for_load_state("networkidle")
                        page.wait_for_timeout(900)  # artwork accent crossfade + page slide
                        page.screenshot(path=str(out / f"{name}-detail-{label}.png"))
                        page.mouse.wheel(0, 520)
                        page.wait_for_timeout(500)
                        page.screenshot(path=str(out / f"{name}-detail-{label}-scrolled.png"))
                        page.get_by_test_id("detail-back").click()
                        page.get_by_test_id(wait).wait_for(state="detached", timeout=5000)
                        page.wait_for_timeout(400)
                    for d_mode, d_section, click, wait, label, dialogs in DRILLS:
                        if (d_mode, d_section) != (mode, section):
                            continue
                        page.get_by_test_id(click).click()
                        page.get_by_test_id(wait).wait_for(timeout=5000)
                        page.wait_for_timeout(500)
                        page.screenshot(path=str(out / f"{name}-{mode}-{label}.png"))
                        for button, d_label in dialogs:
                            open_dialog(page, button, out / f"{name}-dialog-{d_label}.png")
                        go(page, mode, section)
            shoot_profiles(page, name, out)
            shoot_player(page, name, out)
            shoot_readers(page, name, out)
            ctx.close()
        shoot_auth(browser, base, out, only, scheme, "auth")
        browser.close()
    return errors


def shoot_auth(browser, base: str, out: Path, only: list[str], scheme: str, label: str):
    """The signed-out screen (`label` "first-run" before bootstrap, "auth" after), at each viewport."""
    for name in only:
        ctx = browser.new_context(**VIEWPORTS[name], color_scheme=scheme)
        page = ctx.new_page()
        page.goto(base, wait_until="networkidle")
        page.get_by_test_id("auth-submit").wait_for(timeout=10000)
        page.wait_for_timeout(1500)  # the lazy silk background chunk
        page.screenshot(path=str(out / f"{name}-{label}.png"))
        ctx.close()


def shoot_profiles(page, name: str, out: Path):
    """The profile menu, the Profiles dialog and the new-profile form."""
    page.get_by_test_id("profile-switcher-btn").click()
    page.get_by_test_id("manage-profiles-btn").wait_for(timeout=5000)
    page.wait_for_timeout(250)
    page.screenshot(path=str(out / f"{name}-profile-menu.png"))
    page.get_by_test_id("manage-profiles-btn").click()
    page.get_by_test_id("profile-row-Kids").wait_for(timeout=5000)
    page.wait_for_timeout(300)
    page.screenshot(path=str(out / f"{name}-dialog-profiles.png"))
    page.get_by_test_id("add-profile-open").click()
    page.get_by_test_id("new-profile-name").wait_for(timeout=5000)
    page.wait_for_timeout(300)
    page.screenshot(path=str(out / f"{name}-dialog-new-profile.png"))
    page.keyboard.press("Escape")
    page.get_by_test_id("close-profiles-dialog").click()
    page.locator('[role="dialog"]').wait_for(state="detached", timeout=5000)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("out", type=Path)
    ap.add_argument("--only", help="comma-separated viewports: " + ", ".join(VIEWPORTS))
    ap.add_argument("--scheme", choices=["dark", "light"], default="dark")
    ap.add_argument("--keep", action="store_true", help="keep the scratch data dir")
    ap.add_argument("--extra", type=Path, action="append", default=[], help="extra media folder to add as a source")
    ap.add_argument("--card", action="append", default=[], metavar="MODE/SECTION/TITLE",
                    help="also open this card's page, e.g. listen/music/My Album (for --extra media)")
    args = ap.parse_args()
    only = args.only.split(",") if args.only else list(DEFAULT_VIEWPORTS)
    unknown = [v for v in only if v not in VIEWPORTS]
    if unknown:
        ap.error(f"unknown viewport(s): {', '.join(unknown)}")
    args.out.mkdir(parents=True, exist_ok=True)

    work = Path(tempfile.mkdtemp(prefix="prism-test-shots-"))
    tmdb_port, worker_port = free_port(), free_port()
    tmdb = start_mock_tmdb(tmdb_port)
    worker = None
    try:
        subprocess.run(["bash", str(REPO / "tests/fixtures/generate_fixtures.sh"), str(work / "media")],
                       check=True, stdout=subprocess.DEVNULL)
        # An untagged song: filed by its name, then a MusicBrainz suggestion puts it in Pending.
        subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
                        "-map_metadata", "-1", "-c:a", "libmp3lame", "-b:a", "64k",
                        str(work / "media/Unsorted/Lofi Fox - Night Drive.mp3")], check=True)
        mock = f"http://127.0.0.1:{tmdb_port}"
        dead = f"http://127.0.0.1:{free_port()}"
        env = {**os.environ, "PRISM_TMDB_API_BASE_URL": mock, "PRISM_MUSICBRAINZ_API_BASE_URL": f"{mock}/ws/2",
               "PRISM_OPENLIBRARY_API_BASE_URL": mock, "PRISM_COVERART_API_BASE_URL": dead,
               "PRISM_AUDNEXUS_API_BASE_URL": dead, "PRISM_DEEZER_API_BASE_URL": dead,
               "PRISM_ITUNES_API_BASE_URL": dead, "PRISM_TVMAZE_API_BASE_URL": dead,
               "PRISM_AUDIBLE_API_BASE_URL": dead, "PRISM_LRCLIB_API_BASE_URL": dead}
        log = open(work / "worker.log", "wb")
        worker = subprocess.Popen([str(REPO / "target/debug/prism-worker"), "--bind", f"127.0.0.1:{worker_port}",
                                   "--data-dir", str(work / "data"), "--display-name", "Prism"],
                                  env=env, stdout=log, stderr=subprocess.STDOUT)
        base = f"http://127.0.0.1:{worker_port}"
        api = Api(base)
        for _ in range(120):
            try:
                api("GET", "/api/v1/info")
                break
            except Exception:
                time.sleep(0.25)
        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True)
            shoot_auth(browser, base, args.out, only, args.scheme, "first-run")
            browser.close()
        auth = seed(api, work / "media", [p.resolve() for p in args.extra])
        started = time.time()
        errors = shoot(base, auth, args.out, only, args.scheme, work / "media", card_details(args.card))
        shots = sorted(args.out.glob("*.png"))
        print(f"{len(shots)} screenshots in {args.out} ({time.time() - started:.0f}s)")
        for e in errors:
            print(f"page error: {e}", file=sys.stderr)
        return 1 if errors else 0
    finally:
        if worker:
            worker.terminate()
            try:
                worker.wait(timeout=20)
            except subprocess.TimeoutExpired:
                worker.kill()
        tmdb.shutdown()
        if args.keep:
            print(f"kept {work}")
        else:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
