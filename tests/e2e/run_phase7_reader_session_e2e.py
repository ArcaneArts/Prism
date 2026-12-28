"""Open books keep their place when the session's token rotates, recover from lost reads and stop when closed."""

import json
import random
import sys
from urllib.parse import quote
from zipfile import ZipFile

from playwright.sync_api import Error, expect

from run_phase3_web_e2e import SELECT_TEXT_JS, make_epub, make_pdf
from run_phase4_web_e2e import load_fixture_module
from run_phase5_web_e2e import import_files
from run_phase6_web_e2e import go, session_token, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_relay_e2e import encrypted_library
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_web_e2e import capture

ATLAS, LOGBOOK, SURVEY = "Harbor Atlas", "Keeper Logbook", "Coastal Survey"
CBZ, CBR = "Starfall Rangers #1: First Light", "Moon Garden #1: Seeds"
PLATES = 6 * 1024 * 1024
BUOYS = [f"Buoy {i} marks the outer channel at sunrise." for i in range(200)]
CHANNEL_TEXT = " ".join(BUOYS)


def epub(path, title, *, plates=0):
    text = " ".join(f'<span id="p{i}">{line}</span>' for i, line in enumerate(BUOYS))
    make_epub(path, title, None, [("Map", "Introduction"), ("Notes", text), ("Beacon", f"The end of {title}")])
    if plates:
        with ZipFile(path, "a") as archive:
            archive.writestr("OEBPS/plates.bin", random.Random(7).randbytes(plates))


def comics(out):
    module = load_fixture_module("generate_comic_fixtures")
    sys.argv, argv = [sys.argv[0], str(out)], sys.argv
    try:
        module.main()
    finally:
        sys.argv = argv


def library(media):
    epub(media / "Books" / f"{ATLAS}.epub", ATLAS, plates=PLATES)
    epub(media / "Books" / f"{LOGBOOK}.epub", LOGBOOK)
    make_pdf(media / "Books" / f"{SURVEY}.pdf", SURVEY, 12, padding=128 * 1024)
    comics(media / "Comics")


def indexed(api, *titles):
    def books():
        found = {b["title"]: b["id"] for b in api("GET", "/api/v1/read/home")["all_books"]}
        return found if set(titles) <= found.keys() else None

    return wait_until(books, 60, "indexed books")


def prepare(api):
    return indexed(api, ATLAS, LOGBOOK, SURVEY, CBZ, CBR)


def card(page, title):
    go(page, "read", "library")
    return page.get_by_test_id(f"book-card-{title}").last


class Expired:
    """Answer the current token the way the worker does 15 minutes after sign-in."""

    def __init__(self, page, base):
        self.page, self.pattern = page, base + "/api/**"
        self.old = session_token(page)
        self.rejected = []
        page.route(self.pattern, self.answer)

    def answer(self, route):
        req = route.request
        # Refreshing needs only the refresh token, so the worker accepts it after expiry.
        if not req.url.endswith("/auth/refresh") and (req.headers.get("authorization") == f"Bearer {self.old}" or
                                                      f"token={quote(self.old, safe='')}" in req.url):
            self.rejected.append(req.url.split("?")[0])
            route.fulfill(status=401, json={"code": "unauthorized", "message": "Session expired"})
        else:
            route.fallback()

    def refreshed(self):
        self.page.wait_for_function(
            "old => JSON.parse(localStorage.getItem('prism_session_v1')).accessToken !== old", arg=self.old, timeout=30_000)
        assert self.rejected
        # Leave time for a reader that reacts to the new token to start over.
        self.page.wait_for_timeout(700)

    def done(self):
        self.page.unroute(self.pattern, self.answer)


def watch_opens(page):
    opened = []
    page.on("request", lambda r: opened.append(r.url) if r.method == "POST" and r.url.endswith("/playback/session") else None)
    return opened


def refresh_epub(ctx, page, item, title):
    opened = watch_opens(page)
    reports = []
    page.on("request", lambda r: reports.append(r.post_data_json) if r.url.endswith("/me/reading-sessions") else None)
    card(page, title).click()
    where = page.get_by_test_id("epub-chapter-indicator")
    viewport = page.get_by_test_id("epub-content-viewport")
    expect(where).to_contain_text("1 of 3")
    page.get_by_test_id("epub-next-btn").click()
    expect(where).to_contain_text("2 of 3")
    with page.expect_response(lambda r: r.url.endswith(f"/progress/{item}") and
                              r.request.post_data_json["ebook_locator"]["scroll_pct"] > 0.4):
        page.locator("#p95").evaluate("""el => {
            const pane = el.closest('[data-testid="epub-content-viewport"]');
            pane.scrollTop += el.getClientRects()[0].top - 105;
        }""")
    before = page.locator("#p95").evaluate("el => el.getClientRects()[0].top")
    viewport.evaluate("el => { el.firstElementChild.dataset.kept = 'true'; }")

    expired = Expired(page, ctx["base"])
    assert page.evaluate(SELECT_TEXT_JS, ['[data-testid="epub-content-viewport"]', "Buoy 97 marks"])
    page.get_by_test_id("epub-highlight-color-green").click()
    highlight = viewport.locator('[data-color="green"] > div')
    expect(highlight).to_be_visible()
    expired.refreshed()
    expect(where).to_contain_text("2 of 3")
    after = page.locator("#p95").evaluate("el => el.getClientRects()[0].top")
    assert abs(after - before) <= 1, (before, after)
    expect(highlight).to_be_in_viewport()
    assert viewport.evaluate("el => el.firstElementChild.dataset.kept") == "true", "the chapter was rendered again"
    assert len(opened) == 1, f"the token refresh reopened the book ({len(opened)} sessions)"
    saved = ctx["api"]("GET", f"/api/v1/items/{item}")["summary"]["progress"]["ebook_locator"]
    assert saved["page_number"] == 2 and 0.45 < saved["scroll_pct"] < 0.55, saved
    page.get_by_test_id("epub-next-btn").click()
    expect(viewport).to_contain_text(f"The end of {title}")
    page.get_by_test_id("close-epub-btn").click()
    wait_until(lambda: page.wait_for_timeout(20) or any(r["completed"] for r in reports), 5, "reading report", interval_s=0)
    pages = book_pages()
    assert sum(r["pages_read"] for r in reports) == pages, (reports, pages)
    expired.done()
    print(f"[ok] {title} (EPUB) stayed at {after:.1f}px with its highlight and {pages} pages counted once across a token refresh")


def book_pages():
    """One page per short chapter, and one per 1,800 characters of the long one."""
    return 2 + round(len("Notes " + CHANNEL_TEXT) / 1800)


def refresh_pdf(ctx, page, title):
    opened = watch_opens(page)
    page.set_viewport_size({"width": 1080, "height": 540})
    card(page, title).click()
    layer = page.get_by_test_id("pdf-text-layer")
    expect(layer).to_contain_text(f"{title} - Page 1")
    page.get_by_test_id("pdf-next-btn").click()
    expect(layer).to_contain_text(f"{title} - Page 2")
    pane = page.get_by_test_id("pdf-canvas-container").locator("..")
    assert pane.evaluate("el => { el.scrollTop = 240; return el.scrollTop; }") == 240
    pane.evaluate("el => { el.firstElementChild.dataset.kept = 'true'; }")
    expired = Expired(page, ctx["base"])
    page.get_by_test_id("pdf-bookmark-btn").click()
    expired.refreshed()
    expect(page.get_by_test_id("pdf-bookmark-btn")).to_have_attribute("data-bookmarked", "true")
    expect(layer).to_contain_text(f"{title} - Page 2")
    assert pane.evaluate("el => [el.scrollTop, el.firstElementChild.dataset.kept]") == [240, "true"]
    for number in range(3, 10):
        page.get_by_test_id("pdf-next-btn").click()
        expect(layer).to_contain_text(f"{title} - Page {number}")
    assert len(opened) == 1, f"the token refresh reopened the PDF ({len(opened)} sessions)"
    page.get_by_test_id("close-pdf-btn").click()
    page.set_viewport_size({"width": 1400, "height": 900})
    expired.done()
    print(f"[ok] {title} (PDF) kept its scroll position and read seven more pages after a token refresh")


def refresh_comic(ctx, page, title, count):
    opened = watch_opens(page)
    card(page, title).click()

    def shows(index):
        page.wait_for_function("""index => {
            const img = document.querySelector(`[data-testid="comic-page"][data-page="${index}"]`);
            return img && img.complete && img.naturalWidth > 0;
        }""", arg=index, timeout=30_000)

    shows(0)
    # The reader fetches two pages ahead. Let those finish on the first token.
    page.wait_for_timeout(600)
    expired = Expired(page, ctx["base"])
    for index in range(1, count):
        page.get_by_test_id("comic-next-btn").click()
        expect(page.get_by_test_id("comic-page-indicator")).to_have_text(f"Page {index + 1} of {count}")
        shows(index)
    expired.refreshed()
    expect(page.get_by_test_id("comic-reader-modal").get_by_role("alert")).to_have_count(0)
    assert len(opened) <= 1, opened
    page.get_by_test_id("close-comic-btn").click()
    expired.done()
    print(f"[ok] {title} showed all {count} pages after the token it opened with was rejected")


def abandon(page, title, pattern, leave):
    """Hold a real reply, leave the book, then let the late reply through."""
    held = []

    def hold(route):
        if route.request.method != "GET":
            route.fallback()
            return
        held.append((route, route.fetch()))

    page.route(pattern, hold)
    card(page, title).click()
    wait_until(lambda: page.wait_for_timeout(20) or held, 8, "held download", interval_s=0)
    expect(page.get_by_test_id("epub-content-viewport")).to_contain_text("Loading")
    with page.expect_event("requestfailed", predicate=lambda r: r == held[0][0].request, timeout=5000):
        leave()
    page.unroute(pattern, hold)

    def release():
        for route, response in held:
            try:
                route.fulfill(response=response)
            except Error:
                pass  # The browser has already dropped the request.
        page.wait_for_timeout(300)

    return release


def cancel(ctx, page, title, other, pattern):
    release = abandon(page, title, pattern, lambda: page.get_by_test_id("close-epub-btn").click())
    card(page, other).click()
    viewport = page.get_by_test_id("epub-content-viewport")
    where = page.get_by_test_id("epub-chapter-indicator")
    expect(where).to_contain_text("of 3")
    release()
    page.get_by_test_id("epub-toc-btn").click()
    page.get_by_test_id("epub-toc-item-2").click()
    expect(viewport).to_contain_text(f"The end of {other}")
    page.get_by_test_id("close-epub-btn").click()
    expect(page.get_by_test_id("epub-reader-modal")).to_have_count(0)
    print(f"[ok] Closing {title} cancelled its download. The late reply left {other} alone")


def cancel_midway(page, title):
    """Close during a real, slow transfer from storage or the worker."""
    cdp = page.context.new_cdp_session(page)
    cdp.send("Network.enable")
    received, ended = {}, {}
    cdp.on("Network.dataReceived", lambda e: received.update({e["requestId"]: received.get(e["requestId"], 0) + e["dataLength"]}))
    cdp.on("Network.loadingFailed", lambda e: ended.update({e["requestId"]: e.get("canceled")}))
    cdp.on("Network.loadingFinished", lambda e: ended.update({e["requestId"]: False}))
    target = card(page, title)
    target.wait_for()
    limits = {"offline": False, "latency": 0, "uploadThroughput": -1}
    cdp.send("Network.emulateNetworkConditions", {**limits, "downloadThroughput": 512 * 1024})
    target.click()

    def moving():
        page.wait_for_timeout(20)
        return next((key for key, size in received.items() if 256 * 1024 < size < PLATES and key not in ended), None)

    request = wait_until(moving, 10, "partial download", interval_s=0)
    page.get_by_test_id("close-epub-btn").click()
    wait_until(lambda: page.wait_for_timeout(20) or request in ended, 2, "cancelled download", interval_s=0)
    assert ended[request] and received[request] < PLATES / 2, (ended[request], received[request])
    cdp.send("Network.emulateNetworkConditions", {**limits, "downloadThroughput": -1})
    cdp.detach()
    print(f"[ok] Closing {title} midway stopped the transfer after {received[request]:,} of {PLATES:,} bytes")


BUSY = {"status": 503, "body": "busy", "headers": {"Access-Control-Allow-Origin": "*"}}


def shown(page, index):
    page.wait_for_function("""index => {
        const img = document.querySelector(`[data-testid="comic-page"][data-page="${index}"]`);
        return img && img.complete && img.naturalWidth > 0;
    }""", arg=index, timeout=30_000)


def watch_requests(page):
    """The page's requests from now on, by whether each is over."""
    over = {}
    # Chromium never reports the end of some images made in the page.
    page.on("request", lambda request: over.setdefault(request, not request.url.startswith("http")))
    for ending in ("requestfinished", "requestfailed"):
        page.on(ending, lambda request: over.update({request: True}))
    return over


def settle(page, requests):
    """Wait for read-ahead to finish. Chromium reports `networkidle` only once per page load."""
    def quiet():
        count = len(requests)
        page.wait_for_timeout(400)
        # A slow request looks like silence, so the ones already sent have to end first.
        return all(requests.values()) and count == len(requests)

    wait_until(quiet, 60, "read-ahead to finish", interval_s=0)


def start_over(ctx, item, pages):
    ctx["api"]("PUT", f"/api/v1/progress/{item}", {
        "position_ms": 0, "percent_complete": 1 / pages,
        "ebook_locator": {"page_number": 1, "total_pages": pages, "scroll_pct": 1 / pages},
    })


def comic_faults(ctx, page, title, pattern, opening=None):
    """One unreadable page leaves the rest of the comic alone. A failed open can be retried."""
    modal = page.get_by_test_id("comic-reader-modal")
    alert, following = modal.get_by_role("alert"), page.get_by_test_id("comic-next-btn")
    retry = modal.get_by_role("button", name="Retry")
    where = page.get_by_test_id("comic-page-indicator")
    # Start on page one. A comic left near its end would already hold the pages this loses.
    item = prepare(ctx["api"])[title]
    pages = len(ctx["api"]("GET", f"/api/v1/items/{item}/comic")["pages"])
    start_over(ctx, item, pages)
    page.route(opening or pattern, lambda route: route.fulfill(**BUSY), times=1)
    card(page, title).click()
    expect(alert).to_contain_text("Couldn’t open the comic")
    assert "http" not in alert.inner_text() and "503" not in alert.inner_text()
    if title == CBZ:
        capture(page, modal, "comic-open-retry")
    requests = watch_requests(page)
    retry.press("Enter")
    shown(page, 0)
    settle(page, requests)

    # The next turn only fetches a page further on. Losing it must not disturb the one in view.
    page.route(pattern, lambda route: route.fulfill(**BUSY), times=1)
    with page.expect_response(lambda r: r.status == 503):
        following.click()
    shown(page, 1)
    page.wait_for_timeout(300)
    expect(alert).to_have_count(0)
    following.click()
    shown(page, 2)
    settle(page, requests)

    # Keep failing until the reader reaches the page, then recover it in place.
    failing = page.get_by_test_id("comic-spread")
    refused = []
    page.route(pattern, lambda route: (refused.append(True), route.fulfill(**BUSY)))
    turns = 0
    while not alert.count():
        following.click()
        turns += 1
        page.wait_for_timeout(250)
    page.wait_for_timeout(700)
    # Each view wants four pages at most. A lost page must not be requested over and over.
    assert len(refused) <= 4 * turns, (len(refused), turns)
    missing = where.inner_text()
    number = int(missing.split()[1])
    expect(alert).to_contain_text(f"Couldn’t load page {number}.")
    if title == CBZ:
        capture(page, modal, "comic-page-retry")
    page.get_by_test_id("comic-prev-btn").click()
    shown(page, number - 2)
    expect(alert).to_have_count(0)
    following.click()
    expect(alert).to_be_visible()
    page.unroute(pattern)
    retry.click()
    shown(page, number - 1)
    expect(where).to_have_text(missing)
    expect(failing.get_by_role("alert")).to_have_count(0)
    page.get_by_test_id("close-comic-btn").click()
    print(f"[ok] {title} reopened after a 503, kept reading past a lost read-ahead and recovered page {number} in place")


def epub_faults(page, title, pattern):
    """A refused download and a silent one both end with Retry."""
    modal = page.get_by_test_id("epub-reader-modal")
    alert, retry = modal.get_by_role("alert"), modal.get_by_role("button", name="Retry")
    page.route(pattern, lambda route: route.fulfill(**BUSY), times=1)
    card(page, title).click()
    expect(alert).to_contain_text("Couldn’t open the book")
    assert "http" not in alert.inner_text() and "503" not in alert.inner_text()
    if title == LOGBOOK:
        capture(page, modal, "epub-retry")
    held = []
    page.route(pattern, lambda route: held.append(route), times=1)
    with page.expect_event("requestfailed", predicate=lambda r: held and r == held[0].request, timeout=40_000):
        retry.click()
        expect(page.get_by_test_id("epub-content-viewport")).to_contain_text("Loading")
    expect(alert).to_be_visible(timeout=20_000)
    # The reader has cancelled the request. Release Playwright's pending route too.
    held[0].abort()
    retry.press("Enter")
    expect(page.get_by_test_id("epub-chapter-indicator")).to_contain_text("of 3")
    expect(alert).to_have_count(0)
    page.get_by_test_id("close-epub-btn").click()
    print(f"[ok] {title} opened on the third try after a 503 and a download that went silent")


def damaged_epub(page, title, pattern):
    """Another download can't mend a broken file, so the reader says what is wrong and stops there."""
    page.route(pattern, lambda route: route.fulfill(status=200, body=b"not a zip"), times=1)
    card(page, title).click()
    alert = page.get_by_test_id("epub-reader-modal").get_by_role("alert")
    expect(alert).to_contain_text("not a valid ZIP/EPUB archive")
    expect(alert.get_by_role("button")).to_have_count(0)
    page.get_by_test_id("close-epub-btn").click()
    print("[ok] A damaged EPUB said so and offered no Retry")


def leave_session(ctx, page, other, title, pattern):
    """A profile switch in another tab and a revoked session both end an open book's download."""
    def switch():
        other.get_by_test_id("profile-switcher-btn").click()
        other.get_by_test_id("profile-option-Reader").click()
        expect(other.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Reader")

    release = abandon(page, title, pattern, switch)
    release()
    expect(page.get_by_test_id("epub-reader-modal")).to_have_count(0)
    expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Reader")
    print("[ok] Switching profile in another tab closed the book and cancelled its download")

    def revoke():
        ctx["api"]("POST", "/api/v1/auth/logout", token=session_token(page), raw=True)
        page.evaluate("window.dispatchEvent(new Event('focus'))")

    release = abandon(page, title, pattern, revoke)
    release()
    expect(page.get_by_test_id("auth-username")).to_be_visible()
    expect(page.get_by_test_id("epub-reader-modal")).to_have_count(0)
    print("[ok] A session revoked mid-download returned to sign-in without a late book")


def local(ctx, items):
    ctx["api"]("POST", "/api/v1/me/profiles", {
        "name": "Reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
    })
    browser, page, _ = sign_in(ctx, "reader-session")
    stream = ctx["base"] + "/api/v1/stream/**"
    # Open the second tab first. Later it would resume the book left open in this one.
    other = page.context.new_page()
    other.goto(ctx["base"], wait_until="networkidle")
    try:
        refresh_epub(ctx, page, items[ATLAS], ATLAS)
        refresh_pdf(ctx, page, SURVEY)
        refresh_comic(ctx, page, CBZ, 11)
        refresh_comic(ctx, page, CBR, 6)
        cancel(ctx, page, LOGBOOK, ATLAS, stream)
        if ctx["browser"].browser_type.name == "chromium":
            cancel_midway(page, ATLAS)
        comic_faults(ctx, page, CBZ, stream)
        comic_faults(ctx, page, CBR, ctx["base"] + "/api/v1/comics/**", opening="**/api/v1/items/*/comic")
        epub_faults(page, LOGBOOK, stream)
        damaged_epub(page, LOGBOOK, stream)
        leave_session(ctx, page, other, LOGBOOK, stream)
    finally:
        browser.close()
    installed_app(ctx, items)


def installed_app(ctx, items):
    """The installed apps come from another origin than the worker, which hides most response headers from them."""
    app = ctx["base"].replace("127.0.0.1", "localhost")
    browser, page, _ = sign_in({**ctx, "base": app}, "installed-app",
                               init_script=f"window.__PRISM_DEFAULT_API_URL__ = {json.dumps(ctx['base'])};")
    # The scenarios before this one left both further on.
    for title in (SURVEY, CBZ):
        start_over(ctx, items[title], 20)
    try:
        assert page.evaluate("location.origin") == app
        card(page, SURVEY).click()
        layer = page.get_by_test_id("pdf-text-layer")
        for number in (1, 2):
            expect(layer).to_contain_text(f"{SURVEY} - Page {number}", timeout=20_000)
            page.get_by_test_id("pdf-next-btn").click()
        page.get_by_test_id("close-pdf-btn").click()
        card(page, CBZ).click()
        shown(page, 0)
        page.get_by_test_id("close-comic-btn").click()
        card(page, LOGBOOK).click()
        expect(page.get_by_test_id("epub-chapter-indicator")).to_contain_text("1 of 3", timeout=20_000)
        print("[ok] A PDF, a comic and an EPUB opened from another origin, like in the installed apps")
    finally:
        browser.close()


def remote(ctx, items):
    api = ctx["api"]
    encrypted_library(api)
    folder = ctx["worker_log"].parent / "uploads"
    sealed, chart = "Sealed Atlas", "Sealed Survey"
    epub(folder / f"{sealed}.epub", sealed, plates=PLATES)
    make_pdf(folder / f"{chart}.pdf", chart, 12, padding=128 * 1024)
    browser, page, _ = sign_in(ctx, "reader-storage")
    storage = f"http://{ctx['s3_host']}/**"
    try:
        import_files(page, [folder / f"{sealed}.epub", folder / f"{chart}.pdf"])
        found = indexed(api, sealed, chart)
        for title in (sealed, chart):
            assert api("GET", f"/api/v1/items/{found[title]}")["files"][0]["is_encrypted_s3"]
        streams = []
        page.on("request", lambda r: streams.append(r.url) if "/api/v1/stream/" in r.url else None)
        for title, item in ((ATLAS, items[ATLAS]), (sealed, found[sealed])):
            refresh_epub(ctx, page, item, title)
            cancel(ctx, page, title, LOGBOOK, storage)
            if ctx["browser"].browser_type.name == "chromium":
                cancel_midway(page, title)
        for title in (SURVEY, chart):
            refresh_pdf(ctx, page, title)
        refresh_comic(ctx, page, CBZ, 11)
        comic_faults(ctx, page, CBZ, storage)
        for title in (ATLAS, sealed):
            epub_faults(page, title, storage)
        assert not streams, streams
        print("[ok] Raw and encrypted MinIO books read directly throughout, without worker media requests")
    finally:
        browser.close()


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(library, prepare, local, webkit=webkit)
        run_remote(remote, fixture=library, prepare_items=prepare, webkit=webkit, link_ttl=None)
