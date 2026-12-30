#!/usr/bin/env python3
"""Headless Playwright E2E for Prism Phase 4 (Part A).

One live prism-worker (embedded web UI, temp data dir, every online catalog pointed nowhere),
Docker MinIO behind an encrypted S3 source, and headless Chromium. The library mixes a local
folder of fixtures with the encrypted S3 source that Import All uploads to. Each section is a
function; `PRISM_P4_ONLY=metrics,comics` runs a subset while iterating.

  * metrics: an admin turns Prometheus metrics on in Settings, copies the token from the dialog
    (shown once), scrapes /metrics with it (401 without), rotates it and turns metrics off (404).
  * comics: CBZ, real RAR5 CBR and a zip named .cbr are scanned with ComicInfo, cover and page
    count; the reader turns pages, shows spreads (double pages alone) and right-to-left manga;
    progress follows the reader into a second browser context; a CBZ uploaded through Import
    All to encrypted S3 reads straight from MinIO with 0 worker media requests.
  * offline: Settings -> Offline registers a device, adds a bookshelf rule, evaluates the plan,
    applies a storage budget (showing skipped files), and runs Sync now through the platform vault
    adapter to download and report encrypted S3 files.
  * casting: WebKit AirPlay picker + local-to-signed-URL wireless handoff, and mocked Google Cast
    Web Sender SDK session on an encrypted S3 movie (worker-decrypted signed URL, play/pause/seek,
    progress sync, and receiver disconnect revocation).
  * tv: 1920x1080 keyboard-only TV mode (?tv=1) signs in via device code approved from Settings /
    QR deep link, navigates shelves with arrow keys, opens a movie, plays, skips the intro with
    Enter, and navigates back with Escape.
"""

import importlib.util
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from playwright.sync_api import sync_playwright  # noqa: E402

from player_ui import reveal_video_controls  # noqa: E402
from run_phase2_web_e2e import pick_free_port, plain_start, sigv4_put_bucket_and_cors, start_minio, stop_minio, stored_file_keys  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
ADMIN_PASSWORD = "prism-p4-pass-123"
BUCKET = "prism-p4-e2e-bucket"


def load_fixture_module(name: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / "tests" / "fixtures" / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def wait_until(fn, timeout_s: float, what: str, interval_s: float = 0.25, *, exact: bool = False):
    """Poll `fn` until it returns something true.

    The limit only stops a hang, so a busy host always gets 20 s. That stays under the 30 s after which
    the app and the worker retry or forget things by themselves. Pass `exact` when a longer wait could
    pass for that reason instead of the one under test.
    """
    deadline = time.monotonic() + (timeout_s if exact else max(timeout_s, 20))
    last = None
    while time.monotonic() < deadline:
        try:
            last = fn()
            if last:
                return last
        except Exception as e:  # noqa: BLE001
            last = e
        else:
            last = last if last is not None else "falsy"
        time.sleep(interval_s)
    raise AssertionError(f"timed out waiting for {what} (last: {last!r})")


def make_media(media_dir: Path, upload_dir: Path):
    """Comic, movie and music fixtures in the local folder, plus encrypted upload fixtures."""
    comics = load_fixture_module("generate_comic_fixtures")
    out = media_dir / "Comics"
    sys.argv, argv = [sys.argv[0], str(out)], sys.argv
    try:
        comics.main()
    finally:
        sys.argv = argv
    (out / "Starfall Rangers 002.cbr").rename(out / "Starfall Rangers 002 (of 12) (2022).cbr")

    movies_dir = media_dir / "Movies" / "Starlight Odyssey (2024)"
    movies_dir.mkdir(parents=True, exist_ok=True)
    local_movie = movies_dir / "Starlight Odyssey (2024) {tmdb-77701}.mp4"
    subprocess.run([
        "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "testsrc=duration=12:size=320x180:rate=24",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=12",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
        "-c:a", "aac", "-b:a", "64k", str(local_movie),
    ], check=True)

    # VP9/Opus WebM: Playwright's Chromium has no H.264, so the HTML5 fallback check plays this.
    webm_dir = media_dir / "Movies" / "Comet Trail (2024)"
    webm_dir.mkdir(parents=True, exist_ok=True)
    subprocess.run([
        "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "testsrc=duration=8:size=320x180:rate=24",
        "-f", "lavfi", "-i", "sine=frequency=330:duration=8",
        "-c:v", "libvpx-vp9", "-b:v", "200k", "-deadline", "realtime", "-cpu-used", "8",
        "-c:a", "libopus", "-b:a", "48k", str(webm_dir / "Comet Trail (2024) {tmdb-77703}.webm"),
    ], check=True)

    music_dir = media_dir / "Music" / "Solar Winds"
    music_dir.mkdir(parents=True, exist_ok=True)
    subprocess.run([
        "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "sine=frequency=528:duration=6",
        "-c:a", "libmp3lame", "-b:a", "96k",
        "-metadata", "title=Orbiting Home", "-metadata", "artist=Solar Winds",
        "-metadata", "album=Apogee", "-metadata", "track=1", "-metadata", "date=2024",
        str(music_dir / "01 - Orbiting Home.mp3"),
    ], check=True)

    import zipfile

    upload = upload_dir / "Vault Rangers 009.cbz"
    with zipfile.ZipFile(upload, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("ComicInfo.xml", comics.comic_info("Vault Rangers", "9", "Cipher Night", "Ada Vance", 2023, False, 5))
        for name, data in comics.pages(5, prefix="vr_"):
            z.writestr(name, data)

    untagged = upload_dir / "Solar Patrol 004 (2020) (Digital) (Red-Team).cbz"
    with zipfile.ZipFile(untagged, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, data in comics.pages(3, prefix="sp_"):
            archive.writestr(name, data)

    video_upload = upload_dir / "Nebula Drift (2024) {tmdb-77702}.mp4"
    shutil.copyfile(local_movie, video_upload)
    return upload, untagged, video_upload


class Api:
    def __init__(self, base: str, token: str | None = None):
        self.base = base
        self.token = token

    def __call__(self, method: str, path: str, body=None, token: str | None = None, raw: bool = False):
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(f"{self.base}{path}", data=data, method=method)
        if data is not None:
            req.add_header("Content-Type", "application/json")
        tok = token or self.token
        if tok:
            req.add_header("Authorization", f"Bearer {tok}")
        try:
            with urllib.request.urlopen(req, timeout=90) as r:
                payload = r.read()
                if raw:
                    return r.status, dict(r.headers), payload
                return json.loads(payload) if payload else None
        except urllib.error.HTTPError as e:
            if raw:
                return e.code, dict(e.headers), e.read()
            raise RuntimeError(f"{method} {path} -> {e.code}: {e.read()[:300]!r}") from None


def scrape(base: str, token: str | None):
    req = urllib.request.Request(f"{base}/metrics")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace")


def go(page, mode, section=None):
    page.get_by_test_id(f"nav-{mode}").click()
    page.locator(f'[data-testid="desktop-sidebar"][data-mode="{mode}"]').wait_for(timeout=30_000)
    if section and section != page.get_by_test_id(f"nav-{mode}").get_attribute("data-section"):
        page.get_by_test_id(f"{mode}-sub-{section}").click()


def shot(ctx, page, name, reveal=None):
    """Screenshots for review when PRISM_P4_SHOTS names a folder (light and dark).

    `reveal` is a locator scrolled into view at each width, for controls below the phone fold.
    """
    out = os.environ.get("PRISM_P4_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    size = page.viewport_size
    for device, viewport in (("desktop", size), ("phone", {"width": 390, "height": 844})):
        page.set_viewport_size(viewport)
        if reveal is not None:
            reveal.scroll_into_view_if_needed()
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(400)
            page.screenshot(path=str(Path(out) / f"p4-{device}-{name}-{scheme}.png"))
    page.set_viewport_size(size)
    page.emulate_media(color_scheme="light")
    page.wait_for_timeout(300)


# ---- Sections ----------------------------------------------------------------------------------


def section_metrics(ctx):
    page, base = ctx["admin_page"], ctx["base"]
    status, _ = scrape(base, None)
    assert status == 404, f"metrics should be off by default, got {status}"

    go(page, "admin", "settings")
    page.get_by_test_id("metrics-state").wait_for()
    assert page.get_by_test_id("metrics-state").inner_text() == "Off"
    page.get_by_test_id("admin-edit-metrics").click()
    page.get_by_test_id("metrics-turn-on").click()
    token_input = page.get_by_test_id("metrics-token")
    token_input.wait_for()
    token = token_input.input_value()
    assert len(token) >= 32, token
    config = page.get_by_test_id("metrics-config").inner_text()
    assert f"credentials: {token}" in config and "job_name: prism" in config, config
    assert page.get_by_test_id("metrics-state").inner_text() == "On"
    shot(ctx, page, "metrics-dialog")

    status, _ = scrape(base, None)
    assert status == 401, status
    status, body = scrape(base, token)
    assert status == 200, status
    assert "prism_build_info" in body and 'route="/api/v1/admin/settings/metrics"' in body, body[:2000]
    print("[ok] Metrics: turned on in Settings, token shown once and in the sample config; 401 without it, 200 with it")

    page.get_by_test_id("metrics-rotate").click()
    page.wait_for_function(
        "(old) => document.querySelector('[data-testid=\"metrics-token\"]')?.value !== old", arg=token
    )
    new_token = token_input.input_value()
    assert scrape(base, token)[0] == 401 and scrape(base, new_token)[0] == 200
    page.get_by_test_id("metrics-turn-off").click()
    page.get_by_test_id("metrics-dialog").wait_for(state="detached")
    page.wait_for_function("() => document.querySelector('[data-testid=\"metrics-state\"]')?.textContent === 'Off'")
    assert scrape(base, new_token)[0] == 404
    print("[ok] Metrics: a new token retires the old one; turning off answers 404")


def book_by_title(api, title):
    return next((b for b in api("GET", "/api/v1/read/home")["all_books"] if b["title"] == title), None)


def new_reader_page(ctx, label):
    """A second signed-in context for the same admin, with its MinIO and worker media requests."""
    bctx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900})
    bctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ")"
    )
    pg = bctx.new_page()
    rec = {"minio": [], "worker_media": []}

    def on_request(req):
        if f"127.0.0.1:{ctx['minio_port']}" in req.url:
            rec["minio"].append((req.method, req.headers.get("range", "")))
        if any(f"{ctx['base']}{p}" in req.url for p in ("/api/v1/stream/", "/api/v1/transcode/", "/api/v1/comics/")):
            rec["worker_media"].append(req.url)

    pg.on("request", on_request)
    pg.on("console", lambda m: print(f"[{label}:{m.type}] {m.text}") if m.type == "error" else None)
    pg.on("pageerror", lambda e: print(f"[{label}:pageerror] {e}"))
    pg.goto(ctx["base"], wait_until="networkidle")
    pg.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    return bctx, pg, rec


def open_comic(page, title):
    go(page, "read", "library")
    page.get_by_test_id("read-filter-comic").click()
    page.get_by_test_id(f"book-card-{title}").click()
    page.get_by_test_id("comic-reader-modal").wait_for(timeout=10_000)
    page.wait_for_function(
        "() => { const i = document.querySelector('[data-testid=\"comic-page\"]'); return !!i && i.complete && i.naturalWidth > 0; }",
        timeout=15_000,
    )


def indicator(page):
    return page.get_by_test_id("comic-page-indicator").inner_text()


def wait_indicator(page, text):
    page.wait_for_function(
        "(t) => document.querySelector('[data-testid=\"comic-page-indicator\"]')?.innerText === t", arg=text, timeout=10_000
    )


def section_comics(ctx):
    api, page = ctx["api"], ctx["admin_page"]
    rangers, garden, rangers2 = "Starfall Rangers #1: First Light", "Moon Garden #1: Seeds", "Starfall Rangers #2"

    # Scanner: real format, ComicInfo, cover and page count.
    titles = lambda: sorted(b["title"] for b in api("GET", "/api/v1/read/home")["all_books"])  # noqa: E731
    wait_until(lambda: {rangers, garden, rangers2} <= set(titles()) or None, 60, "comics to be scanned")
    formats = {}
    for title, want_pages in ((rangers, 11), (garden, 6), (rangers2, 4)):
        book = book_by_title(api, title)
        formats[title] = book["ebook_format"]
        m = api("GET", f"/api/v1/items/{book['id']}/comic")
        assert len(m["pages"]) == want_pages, (title, len(m["pages"]))
        assert book["poster_artifact_id"], f"{title} has no cover"
    # The .cbr that is really a zip is filed by its magic bytes, so it reads like any CBZ.
    assert formats == {rangers: "cbz", garden: "cbr", rangers2: "cbz"}, formats
    m = api("GET", f"/api/v1/items/{book_by_title(api, garden)['id']}/comic")
    assert m["reading_direction"] == "rtl" and m["format"] == "rar" and m["delivery"] == "worker", m
    m2 = api("GET", f"/api/v1/items/{book_by_title(api, rangers2)['id']}/comic")
    assert m2["format"] == "zip" and m2["delivery"] == "client_ranged", m2
    print(f"[ok] Comics scanned: CBZ, RAR5 CBR and a zip named .cbr (formats {formats}), ComicInfo titles, covers, page counts")

    # Reader: page turns, spreads with the double page alone, keyboard.
    page.reload(wait_until="networkidle")
    go(page, "read", "library")
    page.get_by_test_id("read-filter-comic").click()
    page.get_by_test_id(f"book-card-{garden}").wait_for()
    assert page.locator('[data-testid^="book-card-"]').count() == 3
    shot(ctx, page, "read-comics")
    open_comic(page, rangers)
    assert indicator(page) == "Page 1 of 11", indicator(page)
    assert "Worker Stream (Ranged Zip)" in page.get_by_test_id("comic-delivery-badge").inner_text()
    page.get_by_test_id("comic-next-btn").click()
    wait_indicator(page, "Page 2 of 11")
    page.keyboard.press("ArrowRight")
    wait_indicator(page, "Page 3 of 11")
    shot(ctx, page, "comic-single")
    page.get_by_test_id("comic-spread-btn").click()
    wait_indicator(page, "Pages 2–3 of 11")
    page.wait_for_function("() => document.querySelectorAll('[data-testid=\"comic-page\"]').length === 2", timeout=10_000)
    shot(ctx, page, "comic-spread")
    page.keyboard.press("Home")
    wait_indicator(page, "Page 1 of 11")
    seen = []
    while True:
        seen.append(page.get_by_test_id("comic-spread").get_attribute("data-pages"))
        if not page.get_by_test_id("comic-next-btn").is_enabled():
            break
        page.keyboard.press("ArrowRight")
        page.wait_for_function(
            "(prev) => document.querySelector('[data-testid=\"comic-spread\"]')?.dataset.pages !== prev", arg=seen[-1], timeout=5000
        )
    # Page 6 is a DoublePage in ComicInfo, so it stands alone.
    assert seen == ["0", "1,2", "3,4", "5", "6,7", "8,9", "10"], f"spread grouping: {seen}"
    print(f"[ok] Comic reader: next button, arrow keys, spreads with the cover and the double page alone: {seen}")
    page.get_by_test_id("comic-spread-btn").click()

    # Fit and zoom.
    page.get_by_test_id("comic-fit-btn").click()
    page.get_by_test_id("comic-zoom-in").click()
    assert page.get_by_test_id("comic-zoom").inner_text() == "125%"
    page.get_by_test_id("comic-zoom-out").click()
    page.get_by_test_id("close-comic-btn").click()
    page.get_by_test_id("comic-reader-modal").wait_for(state="detached")

    # Right to left: the manga opens RTL from ComicInfo; ArrowLeft goes forward.
    open_comic(page, garden)
    assert page.get_by_test_id("comic-rtl-btn").get_attribute("data-rtl") == "true"
    assert "Worker Pages" in page.get_by_test_id("comic-delivery-badge").inner_text()
    page.keyboard.press("ArrowLeft")
    wait_indicator(page, "Page 2 of 6")
    page.keyboard.press("ArrowRight")
    wait_indicator(page, "Page 1 of 6")
    page.get_by_test_id("comic-spread-btn").click()
    page.keyboard.press("ArrowLeft")
    wait_indicator(page, "Pages 2–3 of 6")
    imgs = page.locator('[data-testid="comic-page"]')
    order = [imgs.nth(i).get_attribute("data-page") for i in range(imgs.count())]
    assert order == ["2", "1"], f"RTL spread should show page 3 on the left: {order}"
    shot(ctx, page, "comic-rtl")
    page.get_by_test_id("comic-spread-btn").click()
    page.get_by_test_id("close-comic-btn").click()
    print("[ok] Right to left: manga opens RTL, ArrowLeft turns forward, spreads read right to left")

    # Progress sync: page 4 in this context, a second context opens on page 4.
    open_comic(page, rangers)
    # It resumes where the spread walk ended (the last page).
    wait_indicator(page, "Page 11 of 11")
    page.keyboard.press("Home")
    wait_indicator(page, "Page 1 of 11")
    for _ in range(3):
        page.keyboard.press("ArrowRight")
    wait_indicator(page, "Page 4 of 11")
    book_id = book_by_title(api, rangers)["id"]
    wait_until(
        lambda: (api("GET", f"/api/v1/items/{book_id}/comic")["progress_page"] == 3), 10, "progress to save"
    )
    page.get_by_test_id("close-comic-btn").click()
    other_ctx, other, _ = new_reader_page(ctx, "second")
    open_comic(other, rangers)
    wait_indicator(other, "Page 4 of 11")
    other.get_by_test_id("comic-next-btn").click()
    wait_indicator(other, "Page 5 of 11")
    other.get_by_test_id("close-comic-btn").click()
    wait_until(lambda: api("GET", f"/api/v1/items/{book_id}/comic")["progress_page"] == 4, 10, "second context progress")
    open_comic(page, rangers)
    wait_indicator(page, "Page 5 of 11")
    page.get_by_test_id("close-comic-btn").click()
    other_ctx.close()
    # ComicInfo series and number (and "002" in a file name) make a series like EPUB series do.
    series = {s["series_name"]: s for s in api("GET", "/api/v1/me/series-progress")}
    assert series.get("Starfall Rangers", {}).get("total_items") == 2, series
    assert series["Starfall Rangers"]["in_progress_items"] == 1, series["Starfall Rangers"]
    print("[ok] Progress sync: page 4 opens on page 4 in a second browser context, and page 5 comes back")

    # Encrypted S3 CBZ through Import All, read with 0 worker media requests.
    upload = ctx["comic_upload"]
    go(page, "settings", "import")
    untagged = ctx["untagged_upload"]
    page.get_by_test_id("import-file-input").set_input_files([str(upload), str(untagged)])
    for comic in (upload, untagged):
        page.get_by_test_id(f"import-resolve-{comic.name}").wait_for(timeout=10_000)
        page.get_by_test_id(f"import-row-{comic.name}").get_by_label("Upload anyway").check()
    page.get_by_test_id("start-import-upload-btn").click()
    page.get_by_test_id(f"import-done-{upload.name}").wait_for(timeout=30_000)
    page.get_by_test_id(f"import-done-{untagged.name}").wait_for(timeout=30_000)
    patrol = "Solar Patrol #4"
    book = wait_until(lambda: book_by_title(api, patrol), 60, "untagged issue on encrypted S3")
    detail = api("GET", f"/api/v1/items/{book['id']}")
    assert detail["files"][0]["is_encrypted_s3"] is True
    assert detail["ebook_meta"]["series_name"] == "Solar Patrol" and detail["ebook_meta"]["series_index"] == 4
    vault = "Vault Rangers #9: Cipher Night"
    wait_until(lambda: book_by_title(api, vault), 60, "encrypted comic to be catalogued")
    vault_id = book_by_title(api, vault)["id"]
    files = api("GET", f"/api/v1/items/{vault_id}")["files"]
    assert files[0]["is_encrypted_s3"] is True, files
    enc_ctx, enc, rec = new_reader_page(ctx, "encrypted")
    open_comic(enc, vault)
    assert "Direct Encrypted S3 (Ranged Zip)" in enc.get_by_test_id("comic-delivery-badge").inner_text()
    enc.get_by_test_id("comic-next-btn").click()
    wait_indicator(enc, "Page 2 of 5")
    enc.wait_for_function(
        "() => { const i = document.querySelector('[data-testid=\"comic-page\"][data-page=\"1\"]'); return !!i && i.complete && i.naturalWidth > 0; }",
        timeout=10_000,
    )
    ranged = [r for m, r in rec["minio"] if m == "GET" and r.startswith("bytes=")]
    assert ranged, f"expected ranged GETs to MinIO, got {rec['minio']}"
    assert rec["worker_media"] == [], f"expected 0 worker media requests, got {rec['worker_media']}"
    shot(ctx, enc, "comic-encrypted")
    enc.get_by_test_id("close-comic-btn").click()
    rec["minio"].clear()
    open_comic(enc, patrol)
    wait_indicator(enc, "Page 1 of 3")
    assert "Direct Encrypted S3 (Ranged Zip)" in enc.get_by_test_id("comic-delivery-badge").inner_text()
    reads = [header for method, header in rec["minio"] if method == "GET" and header.startswith("bytes=")]
    assert reads and not rec["worker_media"]
    print(f"[ok] Untagged {patrol} opened by issue title ({len(reads)} ranged GETs, 0 worker media requests)")
    assert stored_file_keys(enc) == 0, "encrypted CBZ left a file key in localStorage"
    enc_ctx.close()
    print(f"[ok] Encrypted S3 CBZ (Import All) read from MinIO by range ({len(ranged)} ranged GETs, 0 worker media requests)")


def ensure_encrypted_comic(ctx):
    """Ensures the encrypted S3 comic exists even when running PRISM_P4_ONLY=offline."""
    api, page = ctx["api"], ctx["admin_page"]
    vault = "Vault Rangers #9: Cipher Night"
    found = book_by_title(api, vault)
    if found:
        return found
    upload = ctx["comic_upload"]
    go(page, "settings", "import")
    page.get_by_test_id("import-file-input").set_input_files([str(upload)])
    page.get_by_test_id(f"import-resolve-{upload.name}").wait_for(timeout=10_000)
    page.get_by_test_id(f"import-row-{upload.name}").get_by_label("Upload anyway").check()
    page.get_by_test_id("start-import-upload-btn").click()
    page.get_by_test_id(f"import-done-{upload.name}").wait_for(timeout=30_000)
    return wait_until(lambda: book_by_title(api, vault), 60, "encrypted comic to be catalogued")


def section_offline(ctx):
    api, page = ctx["api"], ctx["admin_page"]
    rangers = "Starfall Rangers #1: First Light"
    wait_until(lambda: book_by_title(api, rangers), 60, "local comic scanned")
    local_book = book_by_title(api, rangers)
    vault_book = ensure_encrypted_comic(ctx)

    shelf = api("POST", "/api/v1/bookshelves", {"name": "Commute Reads"})
    api("POST", f"/api/v1/bookshelves/{shelf['id']}/items", {"item_id": vault_book["id"]})
    api("POST", f"/api/v1/bookshelves/{shelf['id']}/items", {"item_id": local_book["id"]})

    # Browser rules management: register device, add bookshelf rule, check planned files + budget skip.
    go(page, "settings", "offline")
    page.get_by_test_id("offline-empty").wait_for(timeout=10_000)
    page.get_by_test_id("offline-register-this").click()
    page.get_by_test_id("offline-device-card").wait_for(timeout=10_000)
    assert "0 files synced" in page.get_by_test_id("offline-space-summary").inner_text()

    page.get_by_test_id("offline-add-rule").click()
    page.get_by_test_id("offline-rule-dialog").wait_for()
    page.get_by_test_id("offline-rule-kind").select_option("bookshelf")
    page.get_by_test_id("offline-rule-target").select_option(shelf["id"])
    page.get_by_test_id("offline-rule-count").fill("5")
    page.get_by_test_id("offline-rule-save").click()
    page.get_by_test_id("offline-rule-dialog").wait_for(state="detached")

    page.get_by_test_id("offline-plan-list").wait_for(timeout=10_000)
    plan_text = page.get_by_test_id("offline-plan-list").inner_text()
    assert vault_book["title"] in plan_text and "Encrypted S3" in plan_text, plan_text
    assert local_book["title"] in plan_text, plan_text
    assert "2 files planned" in page.get_by_test_id("offline-space-summary").inner_text()
    shot(ctx, page, "offline-rules")

    # Apply a tiny budget (0.000001 GB ~ 1 KB) so both comics exceed the limit and move to Skipped.
    page.get_by_test_id("offline-edit-device").click()
    page.get_by_test_id("offline-device-budget").fill("0.000001")
    page.get_by_test_id("offline-device-save").click()
    page.get_by_test_id("offline-device-dialog").wait_for(state="detached")
    page.get_by_test_id("offline-plan-skipped").wait_for(timeout=10_000)
    assert "Over space limit" in page.get_by_test_id("offline-plan-skipped").inner_text()
    shot(ctx, page, "offline-budget-skipped")

    # Clear the budget again.
    page.get_by_test_id("offline-edit-device").click()
    page.get_by_test_id("offline-device-budget").fill("")
    page.get_by_test_id("offline-device-save").click()
    page.get_by_test_id("offline-device-dialog").wait_for(state="detached")
    page.get_by_test_id("offline-plan-list").wait_for(timeout=10_000)
    print("[ok] Offline UI: registered device, added bookshelf rule, verified planned files and budget skip")

    device = api("GET", "/api/v1/offline/devices")["devices"][0]
    temporary = api("POST", "/api/v1/bookshelves", {"name": "Weekend books"})
    updated = api("POST", f"/api/v1/offline/devices/{device['device_id']}/rules", {
        "kind": "bookshelf", "target_id": temporary["id"],
    })
    rule_id = updated["rules"][-1]["id"]
    api("DELETE", f"/api/v1/bookshelves/{temporary['id']}")
    page.reload(wait_until="networkidle")
    go(page, "settings", "offline")
    unavailable = page.get_by_test_id(f"offline-rule-{rule_id}")
    unavailable.wait_for()
    assert "Bookshelf unavailable" in unavailable.inner_text() and temporary["name"] not in unavailable.inner_text()
    assert unavailable.get_attribute("role") is None
    assert page.get_by_test_id(f"offline-rule-toggle-{rule_id}").count() == 0
    shot(ctx, page, "offline-unavailable", reveal=unavailable)
    unavailable.get_by_role("button", name="Remove rule 2: Bookshelf unavailable").press("Enter")
    unavailable.wait_for(state="detached")
    assert page.get_by_test_id(f"offline-rule-{device['rules'][0]['id']}").is_visible()
    page.get_by_test_id("offline-plan-list").wait_for(timeout=10_000)
    assert "2 files planned" in page.get_by_test_id("offline-space-summary").inner_text()
    print("[ok] Offline UI: removed a deleted shelf's rule by keyboard without changing the other plan")

    # Desktop/mobile vault sync flow in a second context with a platform vault adapter.
    password = os.urandom(18).hex()
    member = api("POST", "/api/v1/admin/users", {
        "username": "reader", "display_name": "Reader", "password": password, "is_admin": False,
    })

    def allow_download(enabled):
        api("PUT", f"/api/v1/admin/users/{member['id']}/permissions", {"permissions": [{
            "library_id": ctx["library"]["id"], "access_level": "read", "can_download": enabled, "can_delete": False,
        }]})

    allow_download(True)
    dctx = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    # Drive the real desktop adapter. Only its Tauri transport is doubled.
    dctx.add_init_script("""{
        localStorage.setItem("prism_offline_device_id", "desktop-e2e-vault");
        window.__VAULT_CALLS__ = [];
        window.__COPY_SIZES__ = {};
        const pending = new Map();
        let next = 0;
        window.__TAURI_INTERNALS__ = { async invoke(cmd, args) {
            if (cmd === "offline_copy_sizes") {
                return Object.fromEntries(args.sourceObjectIds.map(id => [id, window.__COPY_SIZES__[id] ?? null]));
            }
            if (cmd === "begin_offline_download") return ++next;
            if (cmd === "download_offline_decrypted") {
                pending.set(args.downloadId, args.decryption);
                if (window.holdDownload) await new Promise(resolve => { window.releaseDownload = resolve; });
            }
            if (cmd === "finish_offline_download") {
                const dec = pending.get(args.downloadId);
                pending.delete(args.downloadId);
                const id = dec.source_object_id;
                window.__VAULT_CALLS__.push([args.publish ? "dl" : "discard", id]);
                if (args.publish) {
                    window.__COPY_SIZES__[id] = dec.plaintext_size_bytes;
                    return "/vault/" + id;
                }
            }
            if (cmd === "remove_offline_copy") {
                delete window.__COPY_SIZES__[args.sourceObjectId];
                window.__VAULT_CALLS__.push(["rm", args.sourceObjectId]);
            }
        } };
    }""")
    dpage = dctx.new_page()
    dpage.goto(ctx["base"], wait_until="networkidle")
    dpage.get_by_test_id("auth-username").fill(member["username"])
    dpage.get_by_test_id("auth-password").fill(password)
    dpage.get_by_test_id("auth-submit").click()
    dpage.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    reader = Api(ctx["base"], dpage.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1')).accessToken"))
    enc_shelf = reader("POST", "/api/v1/bookshelves", {"name": "Encrypted Only"})
    reader("POST", f"/api/v1/bookshelves/{enc_shelf['id']}/items", {"item_id": vault_book["id"]})
    go(dpage, "settings", "offline")
    dpage.get_by_test_id("offline-register-this").click()
    dpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"offline-device-title\"]')?.textContent?.includes('This')"
    )
    dpage.get_by_test_id("offline-add-rule").click()
    dpage.get_by_test_id("offline-rule-kind").select_option("bookshelf")
    dpage.get_by_test_id("offline-rule-target").select_option(enc_shelf["id"])
    dpage.get_by_test_id("offline-rule-save").click()
    dpage.get_by_test_id("offline-rule-dialog").wait_for(state="detached")
    dpage.get_by_test_id("offline-plan-list").wait_for(timeout=10_000)

    download_url = ctx["base"] + "/api/v1/offline/devices/desktop-e2e-vault/download"
    playback_calls = []
    dpage.on("request", lambda request: playback_calls.append(request.method)
             if request.url.endswith("/api/v1/playback/session") else None)

    def revoke_after_plan(route):
        allow_download(False)
        route.continue_()

    dpage.route(download_url, revoke_after_plan, times=1)
    with dpage.expect_response(download_url) as denied:
        dpage.get_by_test_id("offline-sync-now").click()
    assert denied.value.status == 403
    assert "no download access" in dpage.get_by_test_id("offline-sync-warning").inner_text()
    assert dpage.evaluate("() => window.__VAULT_CALLS__") == [] and not playback_calls
    assert reader("GET", "/api/v1/offline/devices")["devices"][0]["held_files"] == 0
    print("[ok] Offline vault sync: revocation after planning denied the download without playback or a vault write")

    allow_download(True)
    dpage.get_by_test_id("offline-sync-now").click()
    dpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"offline-space-summary\"]')?.textContent?.includes('1 file synced')",
        timeout=15_000,
    )
    vault_calls = dpage.evaluate("() => window.__VAULT_CALLS__")
    assert len(vault_calls) == 1 and vault_calls[0][0] == "dl" and not playback_calls, vault_calls
    assert dpage.get_by_test_id("offline-sync-warning").count() == 0

    # Check the real sync code against a desktop bridge that can lose or truncate files.
    report_url = ctx["base"] + "/api/v1/offline/devices/desktop-e2e-vault/report"
    obj = vault_calls[0][1]
    size = dpage.evaluate("id => window.__COPY_SIZES__[id]", obj)
    assert size > 1
    for saved, count in [(size, 1), (None, 2), (size - 1, 3), (size, 3)]:
        dpage.evaluate("([id, bytes]) => { window.__COPY_SIZES__[id] = bytes; }", [obj, saved])
        with dpage.expect_response(report_url) as report:
            dpage.get_by_test_id("offline-sync-now").click()
        assert report.value.json()["held_bytes"] == size
        assert dpage.evaluate("window.__VAULT_CALLS__") == [["dl", obj]] * count, (saved, count)
    print("[ok] Desktop checked actual sizes, repaired missing and truncated copies and kept complete ones")

    # Pause the rule and sync again -> vault removes the file and reports 0 synced.
    dpage.locator('[data-testid^="offline-rule-toggle-"]').first.click()
    dpage.wait_for_function("() => !document.querySelector('[data-testid=\"offline-plan-list\"]')", timeout=10_000)
    dpage.get_by_test_id("offline-sync-now").click()
    dpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"offline-space-summary\"]')?.textContent?.includes('0 files synced')",
        timeout=15_000,
    )
    vault_calls = dpage.evaluate("() => window.__VAULT_CALLS__")
    assert vault_calls == [["dl", obj]] * 3 + [["rm", obj]], vault_calls
    # Hold the result after the native write. Sign out must discard the staged
    # file before the next login, even if the old transfer later reports success.
    dpage.locator('[data-testid^="offline-rule-toggle-"]').first.click()
    dpage.get_by_test_id("offline-plan-list").wait_for()
    reports = []
    dpage.on("request", lambda req: reports.append(req.method) if req.url == report_url else None)
    dpage.evaluate("window.holdDownload = true")
    dpage.get_by_test_id("offline-sync-now").click()
    dpage.wait_for_function("!!window.releaseDownload")
    logout = []
    dpage.route("**/api/v1/auth/logout", lambda route: logout.append(route), times=1)
    dpage.get_by_test_id("profile-switcher-btn").click()
    dpage.get_by_test_id("sign-out-btn").click()
    wait_until(lambda: dpage.wait_for_timeout(20) or logout, 5, "held logout", interval_s=0)
    dpage.wait_for_function("window.__VAULT_CALLS__.at(-1)[0] === 'discard'", timeout=5000)
    logout[0].continue_()
    dpage.get_by_test_id("auth-username").wait_for()
    dpage.get_by_test_id("auth-username").fill("admin")
    dpage.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
    dpage.get_by_test_id("auth-submit").click()
    dpage.get_by_test_id("nav-admin").wait_for()
    assert dpage.evaluate("JSON.parse(localStorage.getItem('prism_session_v1')).user.username") == "admin"
    dpage.evaluate("""async () => {
        window.releaseDownload();
        await new Promise(resolve => setTimeout(resolve, 0));
    }""")
    assert dpage.evaluate("window.__VAULT_CALLS__") == vault_calls + [["discard", obj]]
    assert dpage.evaluate("Object.keys(window.__COPY_SIZES__)") == []
    assert dpage.evaluate("""Object.keys(localStorage).filter(k => k.startsWith("prism_offline_vault:"))
        .every(k => JSON.parse(localStorage.getItem(k)).length === 0)""")
    assert not reports, "old desktop transfer reported files after sign-out"
    print("[ok] Sign-out discarded the staged copy. A late success under a new login wrote no file or report")
    dctx.close()
    print("[ok] Offline vault sync: restoring Download let Sync now store the encrypted S3 book and remove it when paused")


CAST_MOCK_SCRIPT = r"""
(() => {
  window.__AIRPLAY_PICKER_CALLS__ = 0;
  let wireless = false;
  Object.defineProperty(HTMLMediaElement.prototype, 'webkitCurrentPlaybackTargetIsWireless', {
    configurable: true,
    get() { return wireless; },
  });
  HTMLMediaElement.prototype.webkitShowPlaybackTargetPicker = function() {
    window.__AIRPLAY_PICKER_CALLS__ += 1;
  };
  window.__SET_AIRPLAY_WIRELESS__ = (el, val) => {
    wireless = val;
    el.dispatchEvent(new Event('webkitcurrentplaybacktargetiswirelesschanged'));
  };

  const state = {
    options: null,
    session: null,
    loaded: [],
    player: null,
    listeners: {},
    ctxListeners: {},
  };
  window.__CAST_MOCK__ = state;

  function emit(bag, type, ev) {
    for (const fn of (bag[type] || [])) fn(ev || {});
  }

  class RemotePlayer {
    constructor() {
      this.isConnected = true;
      this.isMediaLoaded = true;
      this.isPaused = false;
      this.currentTime = 0;
      this.duration = 12;
      state.player = this;
    }
  }
  class RemotePlayerController {
    constructor(player) { this.player = player; }
    playOrPause() {
      this.player.isPaused = !this.player.isPaused;
      emit(state.listeners, 'isPausedChanged');
    }
    seek() {
      emit(state.listeners, 'currentTimeChanged');
    }
    addEventListener(t, fn) { (state.listeners[t] = state.listeners[t] || []).push(fn); }
    removeEventListener(t, fn) {
      state.listeners[t] = (state.listeners[t] || []).filter((x) => x !== fn);
    }
  }

  const ctx = {
    setOptions(opts) { state.options = opts; },
    async requestSession() {
      state.session = {
        getReceiverFriendlyName: () => 'Living Room TV',
        async loadMedia(req) {
          state.loaded.push(req);
          if (state.player) state.player.currentTime = req.currentTime || 0;
        },
        endSession() {
          state.session = null;
          if (state.player) state.player.isConnected = false;
          emit(state.ctxListeners, 'sessionStateChanged', { sessionState: 'SESSION_ENDED' });
        },
        getMediaSession() { return null; },
        addMessageListener() {},
        removeMessageListener() {},
      };
    },
    getCurrentSession() { return state.session; },
    addEventListener(t, fn) { (state.ctxListeners[t] = state.ctxListeners[t] || []).push(fn); },
    removeEventListener(t, fn) {
      state.ctxListeners[t] = (state.ctxListeners[t] || []).filter((x) => x !== fn);
    },
  };

  window.__CAST_SIMULATE_TIME__ = (sec) => {
    if (!state.player) return;
    state.player.currentTime = sec;
    emit(state.listeners, 'currentTimeChanged');
  };
  window.__CAST_SIMULATE_DISCONNECT__ = () => {
    state.session = null;
    if (state.player) state.player.isConnected = false;
    emit(state.listeners, 'isConnectedChanged');
  };

  window.chrome = window.chrome || {};
  window.chrome.cast = {
    AutoJoinPolicy: { ORIGIN_SCOPED: 'origin_scoped' },
    Image: class { constructor(url) { this.url = url; } },
    media: {
      DEFAULT_MEDIA_RECEIVER_APP_ID: 'CC1AD845',
      GenericMediaMetadata: class {},
      MediaInfo: class { constructor(contentId, contentType) { this.contentId = contentId; this.contentType = contentType; } },
      LoadRequest: class { constructor(media) { this.media = media; this.autoplay = true; this.currentTime = 0; } },
    },
  };
  window.cast = {
    framework: {
      CastContext: { getInstance: () => ctx },
      CastContextEventType: { SESSION_STATE_CHANGED: 'sessionStateChanged' },
      SessionState: { SESSION_ENDED: 'SESSION_ENDED' },
      RemotePlayer,
      RemotePlayerController,
      RemotePlayerEventType: {
        IS_CONNECTED_CHANGED: 'isConnectedChanged',
        IS_PAUSED_CHANGED: 'isPausedChanged',
        CURRENT_TIME_CHANGED: 'currentTimeChanged',
        DURATION_CHANGED: 'durationChanged',
      },
    },
  };
})();
"""


def movie_by_title(api, title):
    for m in api("GET", "/api/v1/watch/movies")["items"]:
        if m["title"] == title:
            return m
    return None


def ensure_encrypted_movie(ctx):
    api, page = ctx["api"], ctx["admin_page"]
    title = "Nebula Drift"
    found = movie_by_title(api, title)
    if found:
        return found
    upload = ctx["video_upload"]
    go(page, "settings", "import")
    page.get_by_test_id("import-file-input").set_input_files([str(upload)])
    page.wait_for_timeout(800)
    resolve = page.get_by_test_id(f"import-resolve-{upload.name}")
    if resolve.count() > 0:
        page.get_by_test_id(f"import-row-{upload.name}").get_by_label("Upload anyway").check()
    page.get_by_test_id("start-import-upload-btn").click()
    page.get_by_test_id(f"import-done-{upload.name}").wait_for(timeout=30_000)
    return wait_until(lambda: movie_by_title(api, title), 60, "encrypted movie to be catalogued")


def unauthed_get(url: str, range_hdr: str | None = None):
    req = urllib.request.Request(url)
    if range_hdr:
        req.add_header("Range", range_hdr)
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return r.status, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def playback_requests(page):
    requests = []
    page.on("request", lambda request: requests.append(request.post_data_json)
            if request.method == "POST" and request.url.endswith("/api/v1/playback/session") else None)
    return requests


def wait_for_movie_frame(page, after):
    page.wait_for_function("""after => {
        const video = document.querySelector('[data-testid="prism-video-element"]');
        return video?.readyState >= 2 && video.videoWidth === 320 && video.videoHeight === 180 &&
            video.currentTime > after && !video.seeking && !video.paused;
    }""", arg=after, timeout=15_000)


def check_codec_retry(page, requests, file_id):
    assert len(requests) == 2, len(requests)
    original, retry = requests
    assert original["capabilities"]["supports_s3_direct_decrypt"] is True
    assert "h264" in original["capabilities"]["video_codecs"]
    assert retry["media_file_id"] == file_id
    for key in ("item_id", "start_position_ms", "audio_stream_index", "subtitle_stream_index"):
        assert retry.get(key) == original.get(key), key
    caps = retry["capabilities"]
    assert caps["supports_s3_direct_decrypt"] is False
    assert "h264" not in caps["video_codecs"] and "vp9" in caps["video_codecs"]
    badge = page.get_by_test_id("playback-delivery-badge")
    assert "Worker HLS" in badge.text_content() and badge.get_attribute("data-file-id") == file_id
    reason = badge.get_attribute("data-reason")
    assert "VP9" in reason, reason
    if not page.evaluate("""MediaSource.isTypeSupported('audio/mp4; codecs="mp4a.40.2"')"""):
        assert "aac" not in caps["audio_codecs"] and "opus" in caps["audio_codecs"] and "Opus" in reason
    return reason


def section_casting(ctx):
    api = ctx["api"]
    enc_movie = ensure_encrypted_movie(ctx)
    detail = api("GET", f"/api/v1/items/{enc_movie['id']}")
    assert detail["files"][0]["is_encrypted_s3"] is True, detail["files"]

    cctx = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    cctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");\n"
        + CAST_MOCK_SCRIPT
    )
    cpage = cctx.new_page()
    requests = playback_requests(cpage)
    cpage.on("console", lambda m: print(f"[cast:{m.type}] {m.text}") if m.type == "error" else None)
    cpage.goto(ctx["base"], wait_until="networkidle")
    cpage.get_by_test_id("watch-tab").wait_for(timeout=15_000)

    # Open the encrypted S3 movie in the video player.
    go(cpage, "watch", "movies")
    cpage.get_by_test_id(f"media-card-{enc_movie['title']}").click(position={"x": 20, "y": 20})
    cpage.get_by_test_id("detail-play-btn").click()
    cpage.get_by_test_id("video-player-modal").wait_for(timeout=15_000)
    cpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"playback-delivery-badge\"]')?.textContent?.includes('Direct Encrypted S3')",
        timeout=15_000,
    )

    # 1. AirPlay picker + wireless handoff from blob: URL to signed worker URL and revocation.
    cpage.get_by_test_id("airplay-btn").wait_for()
    cpage.get_by_test_id("airplay-btn").click()
    assert cpage.evaluate("() => window.__AIRPLAY_PICKER_CALLS__") == 1
    cpage.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(document.querySelector('[data-testid=\"prism-video-element\"]'), true)")
    cpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"prism-video-element\"]')?.src?.includes('/api/v1/cast/stream/')",
        timeout=10_000,
    )
    airplay_url = cpage.evaluate("() => document.querySelector('[data-testid=\"prism-video-element\"]').src")
    status, chunk = unauthed_get(airplay_url, "bytes=0-31")
    assert status == 206 and len(chunk) == 32 and b"ftyp" in chunk, (status, chunk[:16])
    cpage.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(document.querySelector('[data-testid=\"prism-video-element\"]'), false)")
    wait_until(lambda: unauthed_get(airplay_url)[0] == 401, 10, "AirPlay cast link revoked")
    print("[ok] AirPlay: picker called, wireless switch swapped encrypted blob: to signed worker URL, disconnect revoked it")

    # 2. Chromecast: start session, verify signed worker URL, pause/seek, progress sync, and receiver disconnect.
    reveal_video_controls(cpage)
    cpage.get_by_test_id("chromecast-btn").click()
    cpage.get_by_test_id("cast-active-bar").wait_for(timeout=10_000)
    assert "Living Room TV" in cpage.get_by_test_id("cast-receiver-name").inner_text()
    loaded = cpage.evaluate("() => window.__CAST_MOCK__.loaded")
    assert len(loaded) == 1, loaded
    cast_url = loaded[0]["media"]["contentId"]
    assert "/api/v1/cast/stream/" in cast_url, cast_url
    status, chunk = unauthed_get(cast_url, "bytes=0-31")
    assert status == 206 and b"ftyp" in chunk, (status, chunk[:16])

    cpage.evaluate("() => window.__CAST_SIMULATE_TIME__(7)")
    cpage.get_by_test_id("cast-play-pause-btn").click()
    wait_until(
        lambda: (api("GET", f"/api/v1/items/{enc_movie['id']}")["summary"].get("progress") or {}).get("position_ms") == 7000,
        10,
        "cast progress synced to worker",
    )

    # Also capture Light/Dark screenshots of Cast controls inside Listen's NowPlayingSheet so themed surfaces are verified.
    cpage.get_by_test_id("close-player-btn").click()
    cpage.get_by_test_id("video-player-modal").wait_for(state="detached")
    wait_until(lambda: unauthed_get(cast_url)[0] == 401, 10, "closing player revoked cast link")

    if not cpage.evaluate("""MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"')"""):
        assert len(requests) == 1, "casting started an unnecessary local conversion"
        requests.clear()
        api("PUT", f"/api/v1/progress/{enc_movie['id']}", {"position_ms": 5250, "percent_complete": 0.4375})
        cpage.reload(wait_until="networkidle")
        go(cpage, "watch", "movies")
        cpage.get_by_test_id(f"media-card-{enc_movie['title']}").click(position={"x": 20, "y": 20})
        cpage.get_by_test_id("detail-play-btn").click()
        convert = cpage.get_by_role("button", name="Play through worker")
        convert.wait_for(timeout=15_000)
        assert len(requests) == 1 and requests[0]["start_position_ms"] == 5250
        assert convert.evaluate("button => document.activeElement === button")
        shot(ctx, cpage, "play-through-worker", reveal=convert)
        with cpage.expect_response("**/api/v1/playback/session") as replacement:
            convert.press("Enter")
        session_id = replacement.value.json()["session_id"]
        wait_for_movie_frame(cpage, 5.4)
        position = cpage.get_by_test_id("prism-video-element").evaluate("video => video.currentTime")
        assert position < 6.5, position
        reason = check_codec_retry(cpage, requests, detail["files"][0]["id"])
        assert stored_file_keys(cpage) == 0
        with cpage.expect_response(lambda response: response.request.method == "DELETE" and
                                   response.url.endswith(f"/api/v1/transcode/{session_id}")) as stopping:
            cpage.get_by_test_id("close-player-btn").click()
        assert stopping.value.status == 204
        print(f"[ok] Encrypted movie: manual conversion resumed at 5.250 s, playing at {position:.3f} s, stopped ({reason})")

        def receiver_decode(route):
            status, movie = unauthed_get(route.request.url)
            assert status == 200 and b"ftyp" in movie[:32]
            webm = subprocess.run([
                "ffmpeg", "-nostdin", "-v", "error", "-i", "pipe:0",
                "-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8",
                "-c:a", "libopus", "-f", "webm", "pipe:1",
            ], input=movie, capture_output=True, check=True)
            route.fulfill(body=webm.stdout, content_type="video/webm")

        requests.clear()
        cpage.get_by_test_id("detail-play-btn").click()
        convert.wait_for(timeout=15_000)
        video = cpage.get_by_test_id("prism-video-element")
        cpage.route("**/api/v1/cast/stream/**", receiver_decode)
        video.evaluate("video => window.__SET_AIRPLAY_WIRELESS__(video, true)")
        cpage.wait_for_function("""() => document.querySelector('[data-testid="prism-video-element"]')?.readyState >= 2""", timeout=10_000)
        link = video.evaluate("video => video.src")
        assert "/api/v1/cast/stream/" in link
        video.evaluate("video => { video.pause(); video.playbackRate = 1.25; video.currentTime = 8.625; }")
        cpage.wait_for_function("""() => {
            const video = document.querySelector('[data-testid="prism-video-element"]');
            return !video.seeking && video.readyState >= 2 && Math.abs(video.currentTime - 8.625) < 0.02;
        }""", timeout=10_000)
        video.evaluate("video => window.__SET_AIRPLAY_WIRELESS__(video, false)")
        cpage.unroute("**/api/v1/cast/stream/**", receiver_decode)
        convert.wait_for(timeout=5000)
        wait_until(lambda: unauthed_get(link, "bytes=0-15")[0] == 401, 5, "handback link revoked")
        assert len(requests) == 1 and requests[0]["start_position_ms"] < 8000
        with cpage.expect_response("**/api/v1/playback/session") as retry:
            convert.click()
        assert retry.value.status == 200
        assert requests[1]["start_position_ms"] == 8625, requests[1]["start_position_ms"]
        assert requests[1]["media_file_id"] == detail["files"][0]["id"]
        cpage.wait_for_function("""() => {
            const video = document.querySelector('[data-testid="prism-video-element"]');
            return !video.seeking && video.readyState >= 2 && video.videoWidth === 320;
        }""", timeout=15_000)
        returned = video.evaluate("video => [video.currentTime, video.paused, video.playbackRate]")
        assert abs(returned[0] - 8.625) < 0.05 and returned[1:] == [True, 1.25], returned
        cpage.get_by_test_id("close-player-btn").click()
        cpage.get_by_test_id("video-player-modal").wait_for(state="detached")
        print(f"[ok] AirPlay video handback after local codec failure: worker conversion at {returned[0]:.3f} s, paused at 1.25x")

    def close_before_reply(route):
        response = route.fetch()
        assert unauthed_get(response.json()["url"], "bytes=0-15")[0] == 206
        cpage.get_by_test_id("close-player-btn").click()
        cpage.get_by_test_id("video-player-modal").wait_for(state="detached")
        route.fulfill(response=response)

    cpage.get_by_test_id("detail-play-btn").click()
    cpage.wait_for_function("() => document.querySelector('[data-testid=\"prism-video-element\"]')?.src.startsWith('blob:')", timeout=15_000)
    cpage.route("**/api/v1/cast/links", close_before_reply, times=1)
    with cpage.expect_response("**/api/v1/cast/links") as late:
        cpage.get_by_test_id("prism-video-element").evaluate("video => window.__SET_AIRPLAY_WIRELESS__(video, true)")
    late_url = late.value.json()["url"]
    wait_until(lambda: unauthed_get(late_url, "bytes=0-15")[0] == 401, 5, "closing video revoked late AirPlay link")
    print("[ok] AirPlay close during link creation: late URL went from 206 to 401")

    wait_until(lambda: len(api("GET", "/api/v1/listen/items?kind=track")) >= 1, 30, "music track scanned")
    go(cpage, "listen", "music")
    cpage.locator('[data-testid^="track-row-"] button').first.click()
    cpage.get_by_test_id("mini-player-expand").click()
    cpage.get_by_test_id("now-playing-sheet").wait_for(timeout=10_000)
    cpage.get_by_test_id("chromecast-btn").click()
    cpage.get_by_test_id("cast-active-bar").wait_for(timeout=10_000)
    shot(ctx, cpage, "cast-controls", reveal=cpage.get_by_test_id("cast-active-bar"))

    audio_cast_url = cpage.evaluate("() => window.__CAST_MOCK__.loaded.at(-1).media.contentId")
    assert unauthed_get(audio_cast_url, "bytes=0-15")[0] == 206
    cpage.evaluate("() => window.__CAST_SIMULATE_DISCONNECT__()")
    cpage.get_by_test_id("cast-active-bar").wait_for(state="detached", timeout=10_000)
    wait_until(lambda: unauthed_get(audio_cast_url)[0] == 401, 10, "receiver disconnect revoked audio cast link")
    cctx.close()
    print("[ok] Chromecast: Default Media Receiver loaded signed encrypted-S3 worker stream, synced progress, and revoked link on disconnect")


# The loader message the desktop app's `mpv_load` returns when libmpv isn't installed (copied from
# the headless Rust test's output on a Mac without mpv). Tauri rejects invoke() with that string.
LIBMPV_LOAD_ERROR = (
    "Failed to load libmpv (libmpv.2.dylib: dlopen(libmpv.2.dylib, 0x0005): tried: 'libmpv.2.dylib' (no such file), "
    "'/usr/lib/libmpv.2.dylib' (no such file, not in dyld cache))"
)

# A desktop platform adapter whose mpv bridge records calls. `__MPV_FAIL__` makes load() reject the
# way Tauri does when the Rust command returns Err(String).
MPV_BRIDGE_SCRIPT = r"""
(() => {
  window.__MPV_CALLS__ = [];
  window.__LOOPBACK_CALLS__ = [];
  const call = (name, arg) => { window.__MPV_CALLS__.push([name, arg ?? null]); return Promise.resolve(); };
  const tracks = (aid, sid) => [
    { id: 1, track_type: 'video', title: null, lang: null, codec: 'hevc', selected: true },
    { id: 2, track_type: 'audio', title: 'Stereo', lang: 'eng', codec: 'aac', selected: aid === 2 },
    { id: 3, track_type: 'audio', title: 'Commentary', lang: 'jpn', codec: 'opus', selected: aid === 3 },
    { id: 4, track_type: 'sub', title: null, lang: 'eng', codec: 'subrip', selected: sid === 4 },
  ];
  window.__MPV_EMIT__ = (detail) => window.dispatchEvent(new CustomEvent('prism:mpv-event', { detail }));
  window.__PRISM_PLATFORM__ = {
    runtime: 'desktop',
    getSecret: async () => null, setSecret: async () => {}, deleteSecret: async () => {},
    resolveEncryptedStreamUrl: async (url, dec, mime) => {
      window.__LOOPBACK_CALLS__.push([url, dec.source_object_id, mime]);
      return 'http://127.0.0.1:47999/stream/' + dec.source_object_id;
    },
    mpv: {
      load: (opts) => {
        window.__MPV_CALLS__.push(['load', opts]);
        return window.__MPV_FAIL__ ? Promise.reject(window.__MPV_FAIL__) : Promise.resolve();
      },
      play: () => call('play'), pause: () => call('pause'), seek: (ms) => call('seek', ms),
      setAudioTrack: (id) => { window.__MPV_CALLS__.push(['audio', id]); return Promise.resolve(tracks(id, null)); },
      setSubtitleTrack: (id) => { window.__MPV_CALLS__.push(['sub', id]); return Promise.resolve(tracks(2, id)); },
      setVolume: (v) => call('volume', v), setRate: (r) => call('rate', r), stop: () => call('stop'),
      subscribe: (fn) => {
        const h = (ev) => fn(ev.detail);
        window.addEventListener('prism:mpv-event', h);
        return () => window.removeEventListener('prism:mpv-event', h);
      },
    },
  };
  window.__MPV_TRACKS__ = tracks;
})();
"""


def section_engine(ctx):
    api = ctx["api"]
    enc_movie = ensure_encrypted_movie(ctx)
    webm_movie = wait_until(lambda: movie_by_title(api, "Comet Trail"), 60, "WebM movie catalogued")

    ectx = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    ectx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");\n" + MPV_BRIDGE_SCRIPT
    )
    page = ectx.new_page()
    page.on("console", lambda m: print(f"[engine:{m.type}] {m.text}") if m.type == "error" else None)
    page.goto(ctx["base"], wait_until="networkidle")
    page.get_by_test_id("watch-tab").wait_for(timeout=15_000)

    # Settings > Watch shows the engine switch on desktop and keeps the choice.
    go(page, "settings", "watch")
    page.get_by_test_id("settings-playback-engine").wait_for(timeout=10_000)
    page.get_by_test_id("settings-engine-mpv").click()
    assert page.evaluate("() => localStorage.getItem('prism.player.engine')") == "mpv"
    shot(ctx, page, "settings-player-engine")

    def open_movie(title):
        go(page, "watch", "movies")
        page.get_by_test_id(f"media-card-{title}").click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").click()
        page.get_by_test_id("video-player-modal").wait_for(timeout=15_000)

    # 1. mpv plays encrypted S3 through the loopback decryptor, with mpv's codec list.
    sessions = playback_requests(page)
    open_movie(enc_movie["title"])
    page.wait_for_function("() => document.querySelector('[data-testid=\"video-player-modal\"]')?.dataset.engine === 'mpv'", timeout=15_000)
    assert sessions and "mkv" in sessions[-1]["capabilities"]["containers"] and "hevc" in sessions[-1]["capabilities"]["video_codecs"], sessions
    loopback = page.evaluate("() => window.__LOOPBACK_CALLS__")
    assert len(loopback) == 1 and loopback[0][0].startswith(f"http://127.0.0.1:{ctx['minio_port']}/"), loopback
    loads = [c for c in page.evaluate("() => window.__MPV_CALLS__") if c[0] == "load"]
    assert len(loads) == 1 and loads[0][1]["url"] == f"http://127.0.0.1:47999/stream/{loopback[0][1]}", loads
    assert page.evaluate("() => document.documentElement.classList.contains('prism-native-video')")
    assert page.get_by_test_id("prism-video-element").count() == 0
    assert stored_file_keys(page) == 0, "mpv playback left a file key in localStorage"

    page.evaluate("() => { __MPV_EMIT__({ kind: 'duration', duration_ms: 12000 }); __MPV_EMIT__({ kind: 'tracks', tracks: __MPV_TRACKS__(2, null) }); __MPV_EMIT__({ kind: 'position', position_ms: 4000 }); __MPV_EMIT__({ kind: 'paused', paused: false }); }")
    page.wait_for_function("() => document.querySelector('[data-testid=\"mpv-time\"]')?.textContent === '0:04 / 0:12'", timeout=5_000)
    page.get_by_test_id("mpv-audio-select").select_option("3")
    page.get_by_test_id("mpv-subtitle-select").select_option("4")
    page.get_by_test_id("mpv-rate-select").select_option("1.5")
    page.get_by_test_id("mpv-play-toggle").click()
    calls = [c for c in page.evaluate("() => window.__MPV_CALLS__") if c[0] != "load"]
    assert ["audio", 3] in calls and ["sub", 4] in calls and ["rate", 1.5] in calls and ["pause", None] in calls, calls
    # Progress sync reads mpv's clock: 4 s of 12.
    wait_until(
        lambda: (api("GET", f"/api/v1/items/{enc_movie['id']}")["summary"].get("progress") or {}).get("position_ms") == 4000,
        12, "mpv progress synced to worker",
    )
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached")
    assert not page.evaluate("() => document.documentElement.classList.contains('prism-native-video')")
    assert ["stop", None] in page.evaluate("() => window.__MPV_CALLS__")
    print("[ok] mpv engine: Settings switch, encrypted S3 via loopback URL, mpv capabilities, tracks/rate/pause, progress, stop on close")

    # 2. libmpv fails to load: the real loader message shows and HTML5 plays after renegotiating.
    page.evaluate(f"() => {{ window.__MPV_FAIL__ = {json.dumps(LIBMPV_LOAD_ERROR)}; window.__MPV_CALLS__ = []; }}")
    sessions.clear()
    open_movie(webm_movie["title"])
    page.get_by_test_id("mpv-fallback-notice").wait_for(timeout=15_000)
    assert page.get_by_test_id("mpv-fallback-error").inner_text() == LIBMPV_LOAD_ERROR
    page.wait_for_function(
        "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && v.currentTime > 0.5; }",
        timeout=20_000,
    )
    assert page.evaluate("() => document.querySelector('[data-testid=\"video-player-modal\"]').dataset.engine") == "html5"
    assert len(sessions) == 2 and "mkv" in sessions[0]["capabilities"]["containers"] and "mkv" not in sessions[1]["capabilities"]["containers"], sessions
    assert not page.evaluate("() => document.documentElement.classList.contains('prism-native-video')")
    shot(ctx, page, "mpv-fallback-notice")
    page.get_by_test_id("close-player-btn").click()
    ectx.close()
    print("[ok] libmpv load failure: player showed the loader's message, renegotiated for HTML5 and played")


def shot_tv(page, name):
    out = os.environ.get("PRISM_P4_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    for scheme in ("light", "dark"):
        page.emulate_media(color_scheme=scheme)
        page.wait_for_timeout(350)
        page.screenshot(path=str(Path(out) / f"p4-tv-{name}-{scheme}.png"))
    page.emulate_media(color_scheme="dark")
    page.wait_for_timeout(200)


def section_tv(ctx):
    api, page, base = ctx["api"], ctx["admin_page"], ctx["base"]
    wait_until(lambda: movie_by_title(api, "Starlight Odyssey"), 60, "local movie Starlight Odyssey scanned")
    movie = movie_by_title(api, "Starlight Odyssey")
    api("PUT", f"/api/v1/items/{movie['id']}/markers/intro", {
        "marker_type": "intro", "start_ms": 0, "end_ms": 6000,
    })

    # Verify Link-a-device dialog is reachable from Settings -> General.
    go(page, "settings", "general")
    page.get_by_test_id("settings-link-device").click()
    page.get_by_test_id("link-device-dialog").wait_for()
    page.keyboard.press("Escape")
    page.get_by_test_id("link-device-dialog").wait_for(state="detached")

    # Open a 1920x1080 TV context with NO session (keyboard-only from start to finish).
    tv_ctx = ctx["browser"].new_context(viewport={"width": 1920, "height": 1080}, color_scheme="dark")
    tv_page = tv_ctx.new_page()
    tv_page.on("console", lambda m: print(f"[tv:{m.type}] {m.text}") if m.type == "error" else None)
    tv_page.goto(f"{base}/?tv=1", wait_until="networkidle")
    tv_page.get_by_test_id("tv-user-code").wait_for(timeout=15_000)
    tv_page.wait_for_function(
        "() => { const i = document.querySelector('[data-testid=\"tv-qr-code\"]'); return !!i && i.complete && i.naturalWidth > 0; }",
        timeout=10_000,
    )
    user_code = tv_page.get_by_test_id("tv-user-code").inner_text().strip()
    assert len(user_code) == 9 and "-" in user_code, user_code
    shot_tv(tv_page, "auth")

    # Approve via QR deep link (?link_code=...) on the signed-in admin page.
    page.goto(f"{base}/?link_code={user_code}", wait_until="networkidle")
    page.get_by_test_id("link-device-dialog").wait_for(timeout=10_000)
    page.get_by_test_id("link-device-preview").wait_for(timeout=10_000)
    assert "Prism TV" in page.get_by_test_id("link-device-preview").inner_text()
    shot(ctx, page, "device-link")
    page.get_by_test_id("link-device-approve").click()
    page.get_by_test_id("link-device-done").wait_for(timeout=10_000)
    page.get_by_test_id("link-device-close").click()
    page.get_by_test_id("link-device-dialog").wait_for(state="detached")

    # TV polls and enters Home automatically without touching mouse or keyboard.
    tv_page.get_by_test_id("tv-home").wait_for(timeout=15_000)
    shot_tv(tv_page, "home")

    # Keyboard-only D-pad navigation: Home -> ArrowRight to Movies -> Enter -> ArrowDown to movie card -> Enter.
    tv_page.wait_for_function("() => document.activeElement?.dataset?.testid === 'tv-nav-home'", timeout=5_000)
    tv_page.keyboard.press("ArrowRight")
    tv_page.wait_for_function("() => document.activeElement?.dataset?.testid === 'tv-nav-movies'", timeout=5_000)
    tv_page.keyboard.press("Enter")
    tv_page.get_by_test_id("tv-movies-grid").wait_for(timeout=10_000)

    tv_page.keyboard.press("ArrowDown")
    for _ in range(4):
        focused_id = tv_page.evaluate("() => document.activeElement?.dataset?.testid || ''")
        if focused_id == "tv-card-Starlight Odyssey":
            break
        tv_page.keyboard.press("ArrowRight")
    assert tv_page.evaluate("() => document.activeElement?.dataset?.testid") == "tv-card-Starlight Odyssey"

    tv_page.keyboard.press("Enter")
    tv_page.get_by_test_id("tv-detail").wait_for(timeout=10_000)
    assert tv_page.get_by_test_id("tv-detail-title").inner_text() == "Starlight Odyssey"
    tv_page.wait_for_function("() => document.activeElement?.dataset?.testid === 'tv-play-btn'", timeout=5_000)
    shot_tv(tv_page, "detail")

    # Play movie with Enter, wait for Skip Intro to auto-focus, press Enter to skip intro!
    requests = playback_requests(tv_page)
    tv_page.keyboard.press("Enter")
    tv_page.get_by_test_id("video-player-modal").wait_for(timeout=15_000)
    wait_for_movie_frame(tv_page, 0.15)
    if not tv_page.evaluate("""MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"')"""):
        file_id = api("GET", f"/api/v1/items/{movie['id']}")["files"][0]["id"]
        reason = check_codec_retry(tv_page, requests, file_id)
        print(f"[ok] TV decoded the original movie after one automatic retry ({reason})")
    tv_page.get_by_test_id("skip-intro-btn").wait_for(timeout=15_000)
    tv_page.wait_for_function("() => document.activeElement?.dataset?.testid === 'skip-intro-btn'", timeout=5_000)
    tv_page.keyboard.press("Enter")
    wait_for_movie_frame(tv_page, 6.1)

    # Back (Escape): closes player -> returns to detail -> Escape returns to Movies -> Escape returns to Home.
    tv_page.keyboard.press("Escape")
    tv_page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=10_000)
    tv_page.get_by_test_id("tv-detail").wait_for(timeout=5_000)
    tv_page.keyboard.press("Escape")
    tv_page.get_by_test_id("tv-movies-grid").wait_for(timeout=5_000)
    tv_page.keyboard.press("Escape")
    tv_page.get_by_test_id("tv-home").wait_for(timeout=5_000)
    tv_ctx.close()
    print("[ok] TV mode (1920x1080, keyboard-only): device-code sign-in, D-pad browse, movie detail, play, Skip Intro and Back")


SECTIONS = [
    ("metrics", section_metrics),
    ("comics", section_comics),
    ("offline", section_offline),
    ("casting", section_casting),
    ("tv", section_tv),
    ("engine", section_engine),
]


# ---- Harness -----------------------------------------------------------------------------------


def main():
    worker_bin = ROOT / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit("build the worker first: cargo build --bin prism-worker")
    only = {s for s in os.environ.get("PRISM_P4_ONLY", "").split(",") if s}
    test_data_root = os.environ.get("PRISM_TEST_DATA_DIR")
    if test_data_root:
        Path(test_data_root).mkdir(parents=True, exist_ok=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p4-e2e-", dir=test_data_root))
    data_dir = tmp_dir / "worker-data"
    media_dir = tmp_dir / "media"
    upload_dir = tmp_dir / "to-upload"
    upload_dir.mkdir(parents=True)
    worker_log = tmp_dir / "worker.log"
    worker_proc = None
    minio_id = None
    log_fh = None
    ok = False
    try:
        comic_upload, untagged_upload, video_upload = make_media(media_dir, upload_dir)

        minio_id, minio_port = start_minio(tmp_dir)
        # MinIO answers health checks a moment before its S3 API takes requests (503).
        wait_until(
            lambda: sigv4_put_bucket_and_cors(f"127.0.0.1:{minio_port}", BUCKET, "prismminio", "prismminiosecret") or True,
            60, "MinIO to accept the bucket", interval_s=0.5,
        )

        port = pick_free_port()
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{port}"
        # Tests never call the real catalogs.
        for svc in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "DEEZER", "ITUNES", "TVMAZE", "AUDIBLE", "LRCLIB"):
            env[f"PRISM_{svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        log_fh = open(worker_log, "wb")
        worker_proc = subprocess.Popen([str(worker_bin), "--data-dir", str(data_dir)], env=env, stdout=log_fh, stderr=subprocess.STDOUT)
        base = f"http://127.0.0.1:{port}"
        for _ in range(720):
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
            "password": ADMIN_PASSWORD, "worker_display_name": "Phase 4 E2E",
        })
        api.token = auth["access_token"]
        local_src = api("POST", "/api/v1/admin/sources", {
            "name": "Local Media", "driver_kind": "local_fs", "storage_connection_id": None, "encrypt_s3": False,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media_dir), "access_mode": "read_only",
            "watch_enabled": False,
        })
        conn = api("POST", "/api/v1/admin/storage-connections", {
            "name": "MinIO P4", "endpoint_url": f"http://127.0.0.1:{minio_port}", "presign_public_endpoint_url": None,
            "region": "us-east-1", "bucket": BUCKET, "path_style": True,
            "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
        })
        s3_src = api("POST", "/api/v1/admin/sources", {
            "name": "Encrypted S3", "driver_kind": "s3", "storage_connection_id": conn["id"], "encrypt_s3": True,
            "s3_filename_mode": "object_id", "root_path_or_prefix": "imports", "access_mode": "read_write",
            "watch_enabled": False,
        })
        library = api("POST", "/api/v1/admin/libraries", {
            "name": "Phase 4 Library", "content_type": "mixed", "description": None,
            "default_upload_source_id": s3_src["id"], "default_upload_subpath": None,
            "sources": [
                {"source_id": local_src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False},
                {"source_id": s3_src["id"], "priority": 1, "include_globs": [], "exclude_globs": [], "allow_uploads": True},
            ],
        })

        with sync_playwright() as p:
            browser = plain_start(p.chromium.launch(headless=True))
            bctx = browser.new_context(viewport={"width": 1400, "height": 900})
            page = bctx.new_page()
            page.on("console", lambda m: print(f"[admin:{m.type}] {m.text}") if m.type == "error" else None)
            page.goto(base, wait_until="networkidle")
            page.get_by_test_id("auth-username").fill("admin")
            page.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
            page.get_by_test_id("auth-submit").click()
            page.get_by_test_id("watch-tab").wait_for(timeout=15_000)
            session = page.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1'))")

            ctx = {
                "base": base, "api": api, "browser": browser, "admin_page": page, "tmp": tmp_dir,
                "session": session, "minio_port": minio_port, "library": library, "media_dir": media_dir,
                "comic_upload": comic_upload, "untagged_upload": untagged_upload, "video_upload": video_upload,
            }
            for name, fn in SECTIONS:
                if only and name not in only:
                    continue
                print(f"=== {name} ===")
                fn(ctx)
            browser.close()
        ok = True
        print("PHASE 4 PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        if log_fh:
            log_fh.close()
        if minio_id:
            stop_minio(minio_id)
        if not ok and worker_log.exists():
            print("[debug] worker log tail:\n" + worker_log.read_bytes()[-6000:].decode(errors="replace"))
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 4 E2E worker and temp files cleaned up")


if __name__ == "__main__":
    main()
