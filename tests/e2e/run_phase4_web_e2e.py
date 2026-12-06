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

from run_phase2_web_e2e import pick_free_port, sigv4_put_bucket_and_cors  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
ADMIN_PASSWORD = "prism-p4-pass-123"
MINIO_CONTAINER = "prism-test-minio-p4e2e"
BUCKET = "prism-p4-e2e-bucket"


def load_fixture_module(name: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / "tests" / "fixtures" / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def wait_until(fn, timeout_s: float, what: str, interval_s: float = 0.25):
    deadline = time.time() + timeout_s
    last = None
    while time.time() < deadline:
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
    """Comic fixtures in the local folder, plus a CBZ (its own ComicInfo) for the encrypted upload."""
    comics = load_fixture_module("generate_comic_fixtures")
    out = media_dir / "Comics"
    sys.argv, argv = [sys.argv[0], str(out)], sys.argv
    try:
        comics.main()
    finally:
        sys.argv = argv
    import zipfile

    upload = upload_dir / "Vault Rangers 009.cbz"
    with zipfile.ZipFile(upload, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("ComicInfo.xml", comics.comic_info("Vault Rangers", "9", "Cipher Night", "Ada Vance", 2023, False, 5))
        for name, data in comics.pages(5, prefix="vr_"):
            z.writestr(name, data)
    return upload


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
            with urllib.request.urlopen(req, timeout=30) as r:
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
    page.locator(f'[data-testid="desktop-sidebar"][data-mode="{mode}"]').wait_for(timeout=5000)
    if section and section != page.get_by_test_id(f"nav-{mode}").get_attribute("data-section"):
        page.get_by_test_id(f"{mode}-sub-{section}").click()


def shot(ctx, page, name):
    """Screenshots for review when PRISM_P4_SHOTS names a folder (light and dark)."""
    out = os.environ.get("PRISM_P4_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    size = page.viewport_size
    for device, viewport in (("desktop", size), ("phone", {"width": 390, "height": 844})):
        page.set_viewport_size(viewport)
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
    page.get_by_test_id("import-file-input").set_input_files([str(upload)])
    # The probe sees only the file name and the catalogs are offline here; the worker files the
    # comic from its ComicInfo once uploaded.
    page.get_by_test_id(f"import-resolve-{upload.name}").wait_for(timeout=10_000)
    page.get_by_test_id(f"import-row-{upload.name}").get_by_label("Upload anyway").check()
    page.get_by_test_id("start-import-upload-btn").click()
    page.get_by_test_id(f"import-done-{upload.name}").wait_for(timeout=30_000)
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

    # Desktop/mobile vault sync flow in a second context with a platform vault adapter.
    enc_shelf = api("POST", "/api/v1/bookshelves", {"name": "Encrypted Only"})
    api("POST", f"/api/v1/bookshelves/{enc_shelf['id']}/items", {"item_id": vault_book["id"]})
    dctx = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    dctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
        "localStorage.setItem('prism_offline_device_id', 'desktop-e2e-vault');"
        "window.__VAULT_CALLS__ = [];"
        "window.__PRISM_PLATFORM__ = {"
        "  runtime: 'desktop',"
        "  getSecret: async () => null, setSecret: async () => {}, deleteSecret: async () => {},"
        "  downloadOfflineDecrypted: async (url, dec) => { window.__VAULT_CALLS__.push(['dl', dec.source_object_id, url]); return '/vault/' + dec.source_object_id; },"
        "  removeOfflineCopy: async (id) => { window.__VAULT_CALLS__.push(['rm', id]); }"
        "};"
    )
    dpage = dctx.new_page()
    dpage.goto(ctx["base"], wait_until="networkidle")
    dpage.get_by_test_id("watch-tab").wait_for(timeout=15_000)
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

    dpage.get_by_test_id("offline-sync-now").click()
    dpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"offline-space-summary\"]')?.textContent?.includes('1 file synced')",
        timeout=15_000,
    )
    vault_calls = dpage.evaluate("() => window.__VAULT_CALLS__")
    assert len(vault_calls) == 1 and vault_calls[0][0] == "dl", vault_calls

    # Pause the rule and sync again -> vault removes the file and reports 0 synced.
    dpage.locator('[data-testid^="offline-rule-toggle-"]').first.click()
    dpage.wait_for_function("() => !document.querySelector('[data-testid=\"offline-plan-list\"]')", timeout=10_000)
    dpage.get_by_test_id("offline-sync-now").click()
    dpage.wait_for_function(
        "() => document.querySelector('[data-testid=\"offline-space-summary\"]')?.textContent?.includes('0 files synced')",
        timeout=15_000,
    )
    vault_calls = dpage.evaluate("() => window.__VAULT_CALLS__")
    assert len(vault_calls) == 2 and vault_calls[1][0] == "rm", vault_calls
    dctx.close()
    print("[ok] Offline vault sync: Sync now downloaded encrypted S3 book via playback session and removed it when paused")


SECTIONS = [
    ("metrics", section_metrics),
    ("comics", section_comics),
    ("offline", section_offline),
]


# ---- Harness -----------------------------------------------------------------------------------


def main():
    worker_bin = ROOT / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit("build the worker first: cargo build --bin prism-worker")
    only = {s for s in os.environ.get("PRISM_P4_ONLY", "").split(",") if s}
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p4-e2e-", dir=os.environ.get("PRISM_TEST_DATA_DIR")))
    data_dir = tmp_dir / "worker-data"
    media_dir = tmp_dir / "media"
    upload_dir = tmp_dir / "to-upload"
    upload_dir.mkdir(parents=True)
    worker_log = tmp_dir / "worker.log"
    worker_proc = None
    log_fh = None
    ok = False
    try:
        comic_upload = make_media(media_dir, upload_dir)

        minio_port = pick_free_port()
        subprocess.run(["docker", "rm", "-f", "-v", MINIO_CONTAINER], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run([
            "docker", "run", "-d", "--name", MINIO_CONTAINER, "-p", f"{minio_port}:9000",
            "-e", "MINIO_ROOT_USER=prismminio", "-e", "MINIO_ROOT_PASSWORD=prismminiosecret",
            "cgr.dev/chainguard/minio:latest", "server", "/tmp/minio-data",
        ], check=True, stdout=subprocess.DEVNULL)
        # MinIO answers health checks a moment before its S3 API takes requests (503).
        wait_until(
            lambda: sigv4_put_bucket_and_cors(f"127.0.0.1:{minio_port}", BUCKET, "prismminio", "prismminiosecret") or True,
            60, "MinIO to accept the bucket", interval_s=0.5,
        )

        port = pick_free_port()
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{port}"
        env["PRISM_DATA_DIR"] = str(data_dir)
        # Tests never call the real catalogs.
        for svc in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "DEEZER", "ITUNES", "TVMAZE"):
            env[f"PRISM_{svc}_API_BASE_URL"] = "http://127.0.0.1:9"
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
            browser = p.chromium.launch(headless=True)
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
                "comic_upload": comic_upload,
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
        subprocess.run(["docker", "rm", "-f", "-v", MINIO_CONTAINER], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if not ok and worker_log.exists():
            print("[debug] worker log tail:\n" + worker_log.read_bytes()[-6000:].decode(errors="replace"))
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 4 E2E worker and temp files cleaned up")


if __name__ == "__main__":
    main()
