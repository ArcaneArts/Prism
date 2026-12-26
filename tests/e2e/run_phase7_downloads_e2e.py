"""Titles downloaded from an ordinary library play while the worker is away, across a restart of the app."""

import base64
import hashlib
import io
import json
import os
import re
import signal
import subprocess
import threading
import urllib.request
import zipfile
from contextlib import contextmanager
from functools import partial
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from playwright.sync_api import expect

from run_phase3_web_e2e import make_epub
from run_phase4_web_e2e import load_fixture_module
from run_phase6_web_e2e import (
    audio, episodes_of, go, listen_item, sign_in, start_worker, stop_worker, wait_until, webm,
)
from run_phase7_audio_e2e import VIDEO, run_media_test
from run_phase7_web_e2e import capture

SHOW, SONGS, BOOK = "Harbor Watch", ["Slack Water", "Neap Tide"], "The Lamplighter's Log"
COMIC = "Moon Garden #1: Seeds"
DIST = Path(__file__).resolve().parents[2] / "apps/web/dist"
PLAYER = "document.querySelector('[data-testid=\"prism-audio-element\"]')"


def unseal(sealed, params):
    """PrismCrypt v1, checked chunk by chunk as the apps do."""
    key, salt = base64.b64decode(params["file_key_b64"]), base64.b64decode(params["file_salt_b64"])
    chunk, header, body = params["chunk_size_bytes"] + 16, sealed[:64], sealed[64:]
    parts = [body[at:at + chunk] for at in range(0, len(body), chunk)]
    plain = b"".join(
        AESGCM(key).decrypt(
            hashlib.sha256(b"prismcrypt-v1-nonce" + salt + index.to_bytes(8, "little")).digest()[:12], part,
            header + index.to_bytes(8, "little") + bytes([index == len(parts) - 1]))
        for index, part in enumerate(parts))
    assert len(plain) == params["plaintext_size_bytes"]
    return plain


@contextmanager
def device():
    """What an installed app brings along: its own copy of the interface and a private file store on loopback."""
    files = {}

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *args):
            pass

        def reply(self, status, body=b"", kind="application/octet-stream", **headers):
            self.send_response(status)
            for name, value in {"Content-Type": kind, "Content-Length": len(body), "Access-Control-Allow-Origin": "*",
                                "Access-Control-Expose-Headers": "Content-Range, Accept-Ranges", **headers}.items():
                self.send_header(name.replace("_", "-"), str(value))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path == "/vault/download":
                with urllib.request.urlopen(request["url"]) as sealed:
                    files[request["params"]["source_object_id"]] = unseal(sealed.read(), request["params"])
            elif self.path == "/vault/remove":
                files.pop(request["id"], None)
            self.reply(200, json.dumps({id: len(data) for id, data in files.items()}).encode(), "application/json")

        def do_GET(self):
            path = urlsplit(self.path).path
            if path.startswith("/vault/file/"):
                data, kind = files.get(path.rsplit("/", 1)[1]), "application/octet-stream"
                if data is None:
                    return self.reply(404)
            else:
                asset = DIST / path.lstrip("/")
                asset = asset if asset.is_file() else DIST / "index.html"
                data, kind = asset.read_bytes(), {".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css",
                                                  ".html": "text/html", ".wasm": "application/wasm",
                                                  ".svg": "image/svg+xml"}.get(asset.suffix, "application/octet-stream")
            wanted = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
            if not wanted:
                return self.reply(200, data, kind, Accept_Ranges="bytes")
            start, end = int(wanted[1]), min(int(wanted[2] or len(data) - 1), len(data) - 1)
            self.reply(206, data[start:end + 1], kind, Accept_Ranges="bytes",
                       Content_Range=f"bytes {start}-{end}/{len(data)}")

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", files
        finally:
            server.shutdown()


APP = """(() => {
    const [worker, device] = %s;
    window.__PRISM_DEFAULT_API_URL__ = worker;
    const vault = async (path, body) => {
        const response = await fetch(`${device}/vault/${path}`, {method: 'POST', body: JSON.stringify(body)});
        if (!response.ok) throw Error('The device could not store the file');
        return response.json();
    };
    window.__PRISM_PLATFORM__ = {
        runtime: 'desktop',
        getSecret: async key => localStorage.getItem('secret:' + key),
        setSecret: async (key, value) => localStorage.setItem('secret:' + key, value),
        deleteSecret: async key => localStorage.removeItem('secret:' + key),
        resolveEncryptedStreamUrl: async (url, params, kind) => {
            const held = await vault('sizes', {});
            if (held[params.source_object_id] !== params.plaintext_size_bytes) throw Error('Not on this device');
            window.opened = [...(window.opened ?? []), url];
            return `${device}/vault/file/${params.source_object_id}`;
        },
        downloadOfflineDecrypted: async (url, params) => { await vault('download', {url, params}); return ''; },
        offlineCopySizes: async ids => { const held = await vault('sizes', {}); return Object.fromEntries(ids.map(id => [id, held[id] ?? null])); },
        removeOfflineCopy: async id => { await vault('remove', {id}); },
    };
})()"""


def library(media, *, webkit):
    show = media / "TV" / f"{SHOW} {{tmdb-9800}}" / "Season 01"
    show.mkdir(parents=True)
    for number in (1, 2):
        clip = show / f"{SHOW} - S01E{number:02}.webm"
        webm(clip, 30, 300 + 100 * number)
        if webkit:
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(clip), "-c:v", "libx264", "-preset", "ultrafast",
                            "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart", str(clip.with_suffix(".mp4"))], check=True)
            clip.unlink()
    for index, title in enumerate(SONGS, 1):
        audio(media / "Music" / "Orchid Hall" / "Night" / f"{index:02} {title}.mp3", 20, index * 330,
              tags={"artist": "Orchid Hall", "album": "Night", "track": str(index), "title": title})
    book = media / "Books" / f"{BOOK}.epub"
    book.parent.mkdir()
    comics = load_fixture_module("generate_comic_fixtures")
    comics.write_rar5(book.parent / "Moon Garden v01.cbr", [
        ("ComicInfo.xml", comics.comic_info("Moon Garden", "1", "Seeds", "Rin Aoki", 2019, True, 6)),
        *comics.pages(6, prefix="mg_"),
    ])
    make_epub(book, BOOK, None, [("Dusk", "The first lamp was lit at dusk."), ("Dawn", "The last one burned until dawn.")])


def prepare(api):
    songs = [wait_until(lambda: listen_item(api, "track", title), 120, title)["id"] for title in SONGS]
    episodes = wait_until(lambda: episodes_of(api, SHOW), 120, "episodes")
    book = wait_until(lambda: next((item for item in api("GET", "/api/v1/read/items") if item["title"] == BOOK), None), 120, BOOK)
    comic = wait_until(lambda: next((item for item in api("GET", "/api/v1/read/items") if item["title"] == COMIC), None), 120, COMIC)
    playlist = api("POST", "/api/v1/playlists", {"name": "Night bus", "kind": "manual"})["playlist"]["id"]
    api("POST", f"/api/v1/playlists/{playlist}/items", {"item_ids": songs})
    shelf = api("POST", "/api/v1/bookshelves", {"name": "Night bus"})["id"]
    api("POST", f"/api/v1/bookshelves/{shelf}/items", {"item_id": book["id"]})
    api("POST", f"/api/v1/bookshelves/{shelf}/items", {"item_id": comic["id"]})
    first = min(episodes, key=lambda episode: episode["episode_number"])
    # The rule follows shows someone is watching.
    api("PUT", f"/api/v1/progress/{first['id']}", {"position_ms": 4000, "percent_complete": 4 / 30})
    return {"playlist": playlist, "shelf": shelf, "episode": first, "songs": songs, "book": book["id"], "comic": comic["id"]}


def sync(ctx, page, items):
    api = ctx["api"]
    go(page, "settings", "offline")
    page.get_by_test_id("offline-register-this").click()
    page.get_by_test_id("offline-device-card").wait_for()
    this = page.evaluate("localStorage.getItem('prism_offline_device_id')")
    for kind, target in (("playlist", items["playlist"]), ("bookshelf", items["shelf"]), ("next_episodes", None)):
        api("POST", f"/api/v1/offline/devices/{this}/rules", {"kind": kind, "target_id": target, "item_count": 2})
    page.reload()
    go(page, "settings", "offline")
    expect(page.get_by_test_id("offline-space-summary")).to_contain_text("6 files planned", timeout=30_000)
    page.get_by_test_id("offline-sync-now").click()
    expect(page.get_by_test_id("offline-space-summary")).to_contain_text("6 files synced", timeout=60_000)
    assert not page.get_by_test_id("offline-sync-warning").count()
    for title in (*SONGS, BOOK, COMIC):
        page.get_by_test_id(f"download-{title}").wait_for(timeout=30_000)
    capture(page, page.get_by_test_id("downloads"), "downloads-settings")


def plays_here(page, items, *, resume):
    """Opens one title of each kind from the list. Returns where the episode was left."""
    home = page.get_by_test_id("offline-home")
    home.get_by_test_id(f"download-{SONGS[0]}").click()
    page.wait_for_function(f"{PLAYER}.currentTime > 1 && !{PLAYER}.error", timeout=20_000)
    page.evaluate(f"{PLAYER}.currentTime = {PLAYER}.duration - 1")
    page.get_by_test_id("mini-player-title").filter(has_text=SONGS[1]).wait_for(timeout=20_000)
    page.wait_for_function(f"{PLAYER}.currentTime > 0.5 && !{PLAYER}.paused", timeout=20_000)
    page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()

    home.get_by_test_id(f"download-{items['episode']['title']}").click()
    video = page.get_by_test_id(VIDEO)
    page.wait_for_function("([v, at]) => v && v.currentTime > at + 1 && v.videoWidth > 0", timeout=20_000,
                           arg=[video.element_handle(), resume])
    assert video.evaluate("v => v.currentTime") < resume + 12
    video.evaluate("v => { v.currentTime = 20; }")
    page.wait_for_function("v => v.currentTime > 20.5 && !v.seeking", arg=video.element_handle(), timeout=20_000)
    left = video.evaluate("v => { v.pause(); return v.currentTime; }")
    page.get_by_test_id("close-player-btn").click()

    home.get_by_test_id(f"download-{BOOK}").click()
    page.get_by_text("The first lamp was lit at dusk." if resume < 10 else "The last one burned until dawn.").wait_for(timeout=20_000)
    if resume < 10:
        page.get_by_test_id("epub-next-btn").click()
        page.get_by_text("The last one burned until dawn.").wait_for()
        page.wait_for_timeout(500)
    page.get_by_test_id("close-epub-btn").click()

    comic = home.get_by_test_id(f"download-{COMIC}")
    page.wait_for_function("card => card.querySelector('img')?.naturalWidth > 0", arg=comic.element_handle(), timeout=20_000)
    comic.click()
    expect(page.get_by_test_id("comic-rtl-btn")).to_have_attribute("data-rtl", "true")

    def image(index):
        page.wait_for_function("""i => {
            const img = document.querySelector('[data-testid="comic-page"][data-page="' + i + '"]');
            return img?.complete && img.naturalWidth === 120;
        }""", arg=index, timeout=20_000)

    image(0 if resume < 10 else 1)
    if resume < 10:
        page.keyboard.press("ArrowLeft")
        image(1)
    page.get_by_test_id("close-comic-btn").click()
    return left


def away(ctx, items):
    root, worker, log = ctx["worker_log"].parent, None, None
    with device() as (app, files):
        browser, page, _ = sign_in({**ctx, "base": app}, "downloads", init_script=APP % json.dumps([ctx["base"], app]))
        try:
            sync(ctx, page, items)
            originals = [p.read_bytes() for p in (root / "media").rglob("*") if p.is_file() and p.suffix != ".cbr"]
            assert len(files) == 6 and all(data in files.values() for data in originals)
            packed, = [data for data in files.values() if data not in originals]
            with zipfile.ZipFile(io.BytesIO(packed)) as archive:
                for name, data in load_fixture_module("generate_comic_fixtures").pages(6, prefix="mg_"):
                    assert archive.read(name) == data
            print(f"[ok] Five originals and a RAR comic as ZIP reached the device sealed, {sum(map(len, files.values())):,} bytes")

            go(page, "watch")
            os.kill(ctx["worker_pid"], signal.SIGTERM)
            wait_until(lambda: not (root / "worker" / "pgdata" / "postmaster.pid").exists(), 30, "worker to stop")
            home = page.get_by_test_id("offline-home")
            home.wait_for(timeout=30_000)
            capture(page, home, "downloads-offline")
            left = plays_here(page, items, resume=4)
            print("[ok] With the worker offline, two songs played in order, an episode resumed at 4 s, and both the book and manga opened")

            page.goto("about:blank")
            page.goto(app)
            home.wait_for(timeout=40_000)
            again = plays_here(page, items, resume=left)
            assert page.evaluate("window.opened.length") >= 3
            print(f"[ok] After an offline restart, the episode resumed at {left:.1f} s, the book at its chapter, and the manga on page two")

            worker, log, base = start_worker(ctx["worker_env"], root / "worker", root / "back.log",
                                             port=urlsplit(ctx["base"]).port)
            assert base == ctx["base"]
            home.wait_for(state="hidden", timeout=60_000)

            def synced(item, check):
                progress = ctx["api"]("GET", f"/api/v1/items/{item}")["summary"].get("progress") or {}
                return progress if progress and check(progress) else None

            wait_until(lambda: page.wait_for_timeout(200) or synced(
                items["episode"]["id"], lambda p: abs(p["position_ms"] - again * 1000) < 1500), 30, "the episode's place", interval_s=0)
            wait_until(lambda: synced(items["book"], lambda p: (p.get("ebook_locator") or {}).get("page_number") == 2), 30, "the book's place")
            wait_until(lambda: synced(items["comic"], lambda p: (p.get("ebook_locator") or {}).get("page_number") == 2), 30, "the comic's place")
            print(f"[ok] The worker got all three places when it came back, the episode at {again:.1f} s")
            # This is how WebKit words a request that found nobody.
            ctx["page_errors"][:] = [error for error in ctx["page_errors"] if "due to access control checks" not in error]
        finally:
            browser.close()
            if worker is not None:
                stop_worker(worker, log)
                assert worker.returncode == 0, worker.returncode


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(partial(library, webkit=webkit), prepare, lambda _, items: items, after_restart=away, webkit=webkit)
