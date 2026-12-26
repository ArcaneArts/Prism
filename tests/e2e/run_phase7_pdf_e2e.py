"""Read and annotate a PDF across a disconnection and a second browser."""

from pathlib import Path

from playwright.sync_api import expect

from run_phase3_web_e2e import SELECT_TEXT_JS, make_pdf
from run_phase5_web_e2e import import_files
from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_relay_e2e import encrypted_library
from run_phase7_renewal_e2e import run as run_remote
from run_phase7_web_e2e import capture

TITLE = "Coastal Survey"


def library(media):
    make_pdf(media / "Books" / f"{TITLE}.pdf", TITLE, 4)


def pdf_item(api, title=TITLE):
    return wait_until(lambda: next((b["id"] for b in api("GET", "/api/v1/read/home")["all_books"]
                                   if b["title"] == title), None), 40, f"indexed {title}")


def reading_page(page, number):
    expect(page.get_by_test_id("pdf-page-indicator")).to_have_text(f"Page {number} of 4")
    expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{TITLE} - Page {number}")


def open_library(page):
    page.set_viewport_size({"width": 1080, "height": 540})
    go(page, "read", "library")
    card = page.get_by_test_id(f"book-card-{TITLE}").last
    card.wait_for()
    return card


def with_outline(media):
    make_pdf(media / "Books" / f"{TITLE}.pdf", TITLE, 12, outline=True, padding=128 * 1024)


def expect_previews(page, dialog):
    # Count transferred bytes only after every preview has actually painted its text.
    expect(dialog.locator("canvas")).to_have_count(6)
    page.wait_for_function("""dialog => [...dialog.querySelectorAll('canvas')].every(canvas => {
        const ctx = canvas.getContext('2d');
        const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
        return data.some((value, i) => i % 4 === 0 && value < 200 && data[i+3] === 255);
    })""", arg=dialog.element_handle(), timeout=30_000)


def navigation(ctx, _item):
    browser, page, _ = sign_in(ctx, "pdf-navigation", touch=True)
    try:
        requests = []
        page.on("request", lambda req: requests.append(req.url) if "example.invalid" in req.url else None)
        open_library(page).click()
        layer = page.get_by_test_id("pdf-text-layer")
        expect(layer).to_contain_text(f"{TITLE} - Page 1")
        trigger = page.get_by_role("button", name="Go to page or section")
        dialog = page.get_by_test_id("pdf-contents")
        trigger.press("Enter", timeout=30_000)
        expect(dialog).to_be_visible()
        section = lambda title: dialog.get_by_role("button", name=title, exact=True)
        expect(section("Harbor")).to_be_visible()
        assert not dialog.locator("canvas, a").count()
        assert not section("External").count()
        section("Missing").click()
        expect(dialog.get_by_role("alert")).to_be_visible()
        section("Inlets").press("Enter")
        expect(trigger).to_be_focused()
        expect(layer).to_contain_text(f"{TITLE} - Page 2")
        pane = page.get_by_test_id("pdf-canvas-container").locator("..")
        page.wait_for_function("el => el.scrollTop > 300", arg=pane.element_handle(), timeout=30_000)
        trigger.click()
        section("Harbor").click()
        expect(layer).to_contain_text(f"{TITLE} - Page 7")
        assert pane.evaluate("el => el.scrollTop") == 0
        trigger.click()
        dialog.get_by_role("radio", name="Pages", exact=True).click()
        expect_previews(page, dialog)
        capture(page, dialog, "pdf-contents")
        page.set_viewport_size({"width": 390, "height": 844})
        section("Previous pages").tap()
        expect(dialog.locator("canvas")).to_have_count(6)
        section("Page 4").tap()
        expect(layer).to_contain_text(f"{TITLE} - Page 4")
        expect(dialog).to_have_count(0)
        trigger.tap()
        field = dialog.get_by_role("spinbutton", name="Page number")
        field.fill("13")
        field.press("Enter")
        expect(dialog).to_be_visible()
        field.fill("10")
        field.press("Enter")
        expect(layer).to_contain_text(f"{TITLE} - Page 10")
        trigger.click()
        dialog.get_by_role("radio", name="Pages", exact=True).click()
        page.keyboard.press("Escape")
        expect(dialog).to_have_count(0)
        expect(trigger).to_be_focused()
        assert not requests
        print("[ok] Nested and named PDF destinations, offset, invalid targets, page jumps and six thumbnails at a time")
    finally:
        browser.close()


def page_sizing(ctx, item):
    browser, page, _ = sign_in(ctx, "pdf-layout", touch=True)
    try:
        card = open_library(page)
        page.set_viewport_size({"width": 390, "height": 844})
        card.tap()
        reading_page(page, 1)
        modal = page.get_by_test_id("pdf-reader-modal")
        sheet = page.get_by_test_id("pdf-canvas-container")
        control = modal.get_by_role("button", name="Page size", exact=True)
        spreads = modal.get_by_role("button", name="Two pages", exact=True)

        def fits(mode, count=1):
            page.wait_for_function("""({sheet, mode, count}) => {
                const viewport = sheet.parentElement;
                const style = getComputedStyle(viewport);
                const width = viewport.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
                const height = viewport.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
                const dx = width - sheet.offsetWidth, dy = height - sheet.offsetHeight;
                return sheet.children.length === count && viewport.scrollWidth <= viewport.clientWidth &&
                    dx >= 0 && (mode === 'width' ? dx <= count : dy >= 0 && Math.min(dx,dy) <= count);
            }""", arg={"sheet": sheet.element_handle(), "mode": mode, "count": count}, timeout=30_000)

        fits("width")
        for width in (320, 390, 820, 1280, 1920):
            page.set_viewport_size({"width": width, "height": 620})
            fits("width")
            assert modal.evaluate("""el => [...el.querySelectorAll('button')].every(btn => {
                const r = btn.getBoundingClientRect();
                return r.left >= 0 && r.right <= innerWidth;
            })"""), width
        control.press("Enter")
        capture(page, modal, "pdf-size")
        fit_page = page.get_by_role("menuitemradio", name="Fit page")
        page.keyboard.press("ArrowDown")
        expect(fit_page).to_be_focused()
        page.keyboard.press("Enter")
        expect(control).to_be_focused()
        fits("page")
        spreads.click()
        fits("page", 2)
        page.set_viewport_size({"width": 820, "height": 844})
        fits("page", 2)
        page.get_by_test_id("pdf-annotations-btn").click()
        fits("page", 2)
        page.get_by_test_id("annotations-close").click()
        fits("page", 2)
        page.get_by_test_id("pdf-next-btn").click()
        expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{TITLE} - Page 3")
        fits("page", 2)
        expect(page.get_by_test_id("pdf-next-btn")).to_be_disabled()

        def finished_spread():
            saved = ctx["api"]("GET", f"/api/v1/items/{item}")["summary"]["progress"]
            return saved and saved["completed"] and saved["ebook_locator"]["page_number"] == 3

        wait_until(finished_spread, 6, "final spread completed with its left page as the locator")
        page.set_viewport_size({"width": 390, "height": 844})
        fits("page")
        reading_page(page, 3)
        page.get_by_test_id("pdf-prev-btn").tap()
        reading_page(page, 2)
        page.get_by_test_id("pdf-next-btn").tap()
        reading_page(page, 3)
        control.tap()
        page.get_by_role("menuitemradio", name="Fit width").tap()
        fits("width")
        page.get_by_role("button", name="Zoom in", exact=True).tap()
        page.wait_for_function("el => el.scrollWidth > el.clientWidth", arg=sheet.locator("..").element_handle())
        control.tap()
        page.get_by_role("menuitemradio", name="Fit page").tap()
        fits("page")
        print("[ok] Fit width and fit page followed viewport, notes and spreads. Narrow mode moved one page at a time")
    finally:
        browser.close()


def offline_pdf(ctx, item):
    api = ctx["api"]
    path = f"/api/v1/items/{item}"
    # Older readers saved the end of the page even if the reader was at the top.
    api("PUT", f"/api/v1/progress/{item}", {
        "position_ms": 0, "percent_complete": 0.25,
        "ebook_locator": {"page_number": 1, "total_pages": 4, "scroll_pct": 0.25},
    })
    first, page, _ = sign_in(ctx, "pdf-offline")
    second, other, _ = sign_in(ctx, "pdf-other")
    try:
        # Leave a shelf open on the second device while the first moves on.
        card = open_library(other)
        open_library(page).click()
        reading_page(page, 1)
        pane = page.get_by_test_id("pdf-canvas-container").locator("..")
        assert pane.evaluate("el => el.scrollTop") == 0
        page.get_by_test_id("pdf-next-btn").click()
        reading_page(page, 2)
        first.set_offline(True)
        page.get_by_test_id("pdf-bookmark-btn").click()
        expect(page.get_by_test_id("pdf-bookmark-btn")).to_have_attribute("data-bookmarked", "true")
        assert page.evaluate(SELECT_TEXT_JS, ['[data-testid="pdf-text-layer"]', TITLE])
        page.get_by_test_id("pdf-add-note-btn").click()
        page.get_by_test_id("annotation-note-input").fill("Second sounding")
        page.get_by_test_id("annotation-note-save").click()
        expect(page.get_by_test_id("annotation-note")).to_have_text("Second sounding")
        expect(page.get_by_test_id("annotations-pending")).to_be_visible()
        with page.expect_download() as export:
            page.get_by_test_id("annotations-export-md").click()
        text = Path(export.value.path()).read_text()
        assert "Second sounding" in text and TITLE in text
        assert not api("GET", path + "/annotations")["annotations"]
        page.get_by_test_id("annotations-close").click()
        height = pane.evaluate("el => el.firstElementChild.offsetHeight")
        offset = pane.evaluate("el => { el.scrollTop = 320; return el.scrollTop; }")
        assert offset == 320
        page.wait_for_function("""() => JSON.parse(localStorage.getItem('prism_progress_queue_v1') || '[]')
            .some(q => q.req.ebook_locator?.page_number === 2 && q.req.ebook_locator.scroll_pct > 0.30 && q.req.ebook_locator.scroll_pct < 0.40)""",
            timeout=30_000)
        first.set_offline(False)
        # Reconnecting has to sync them. An open book also retries by itself every 30 s.
        wait_until(lambda: page.wait_for_timeout(30) or len(api("GET", path + "/annotations")["annotations"]) == 2,
                   10, "both annotations", interval_s=0, exact=True)
        saved = api("GET", path + "/annotations")["annotations"]
        assert {a["kind"] for a in saved} == {"bookmark", "highlight"}
        assert all(a["locator"]["page_number"] == 2 for a in saved)
        highlight = next(a for a in saved if a["kind"] == "highlight")
        assert highlight["note_markdown"] == "Second sounding" and highlight["locator"]["rects"]
        print("[ok] Offline PDF bookmark and highlighted note exported locally, then synced exactly once")

        def kept():
            progress = api("GET", path)["summary"]["progress"]
            loc = progress["ebook_locator"]
            return progress if loc["page_number"] == 2 and 0.25 < loc["scroll_pct"] < 0.5 else None

        stored = wait_until(lambda: page.wait_for_timeout(30) or kept(), 8, "synced PDF scroll", interval_s=0)
        card.click()
        reading_page(other, 2)
        other_pane = other.get_by_test_id("pdf-canvas-container").locator("..")
        other.wait_for_function("el => Math.abs(el.scrollTop - 320) <= 2", arg=other_pane.element_handle(), timeout=30_000)
        expect(other.get_by_test_id("pdf-bookmark-btn")).to_have_attribute("data-bookmarked", "true")
        # Zoom and temporary changes to the available space must not overwrite the saved spot.
        other.get_by_role("button", name="Zoom in", exact=True).click()

        def check_zoomed_position():
            other.wait_for_function("""({el, height, offset}) => {
                const zoomed = el.firstElementChild.offsetHeight;
                return zoomed > height && Math.abs(el.scrollTop - offset * zoomed / height) <= 2;
            }""", arg={"el": other_pane.element_handle(), "height": height, "offset": offset}, timeout=30_000)

        check_zoomed_position()
        other.set_viewport_size({"width": 1080, "height": 1500})
        other.wait_for_function("el => el.scrollTop === 0", arg=other_pane.element_handle(), timeout=30_000)
        other.set_viewport_size({"width": 1080, "height": 540})
        check_zoomed_position()
        other.get_by_test_id("pdf-annotations-btn").click()
        expect(other.get_by_test_id("annotation-note")).to_have_text("Second sounding")
        assert kept()["client_updated_at"] == stored["client_updated_at"], "Reopening wrote over progress"
        jump = other.locator('[data-kind="highlight"]').get_by_test_id("annotation-jump")
        jump.press("Enter")
        mark = other.get_by_test_id(f"pdf-highlight-{highlight['id']}").locator(":scope > div").first
        expect(mark).to_be_in_viewport(timeout=30_000)
        other.get_by_test_id("annotations-close").click()
        # A second offline edit on the first browser must not rewind a later page turn.
        first.set_offline(True)
        pane.evaluate("el => { el.scrollTop = 110; }")
        page.wait_for_function("""() => JSON.parse(localStorage.getItem('prism_progress_queue_v1') || '[]')
            .some(q => q.req.ebook_locator?.page_number === 2 && q.req.ebook_locator.scroll_pct < 0.30)""",
            timeout=30_000)
        with other.expect_response(lambda r: r.url.endswith(f"/progress/{item}")
                                   and r.request.post_data_json["ebook_locator"]["page_number"] == 3):
            other.get_by_test_id("pdf-next-btn").click()
        reading_page(other, 3)
        assert other_pane.evaluate("el => el.scrollTop") == 0
        with page.expect_response(f"**/api/v1/progress/{item}") as replay:
            first.set_offline(False)
        kept_position = replay.value.json()
        assert kept_position["stale"] and kept_position["ebook_locator"]["page_number"] == 3
        page.get_by_test_id("close-pdf-btn").click()
        page.get_by_test_id(f"book-card-{TITLE}").last.click()
        reading_page(page, 3)
        print("[ok] Offline scroll replay kept the later page turn from another browser")
        other.get_by_test_id("pdf-annotations-btn").click()
        jump.press("Enter")
        reading_page(other, 2)
        expect(mark).to_be_in_viewport()
        print(f"[ok] Second browser restored page 2 at {offset} px, turned to the top of 3 and jumped back to the highlight")
    finally:
        first.close()
        second.close()


# pdf.js inspects the page dictionaries up front. Each page spans four ranges
# so we can distinguish those reads from downloading every content stream.
REMOTE_PAGES = 12


def raw_library(media):
    make_pdf(media / "Books" / "Soundings.pdf", "Soundings", REMOTE_PAGES, padding=4 * 65536)


def interrupted_storage(ctx, raw):
    api = ctx["api"]
    encrypted_library(api)
    upload = ctx["worker_log"].parent / "Bathymetry.pdf"
    make_pdf(upload, "Bathymetry", REMOTE_PAGES, padding=4 * 65536, outline=True)
    browser, page, _ = sign_in(ctx, "pdf-storage")
    try:
        import_files(page, [upload])
        encrypted = pdf_item(api, "Bathymetry")
        assert api("GET", f"/api/v1/items/{encrypted}")["files"][0]["is_encrypted_s3"]
        streams = []
        page.on("request", lambda r: streams.append(r.method) if "/api/v1/stream/" in r.url else None)
        for item in (raw, encrypted):
            api("PUT", f"/api/v1/progress/{item}", {
                "position_ms": 0, "percent_complete": 2 / REMOTE_PAGES,
                "ebook_locator": {"page_number": 2, "total_pages": REMOTE_PAGES, "scroll_pct": 2 / REMOTE_PAGES},
            })
        go(page, "read", "library")
        for title in ("Soundings", "Bathymetry"):
            failed, interrupted, reads, sizes, totals = [], [], [], [], set()
            truncate = False

            def storage(route):
                req = route.request
                byte_range = req.headers.get("range")
                if not byte_range or req.method != "GET":
                    route.continue_()
                    return
                assert "authorization" not in req.headers
                if byte_range != "bytes=0-0" and not failed:
                    failed.append(byte_range)
                    route.fulfill(status=503, body="Storage unavailable", headers={"Access-Control-Allow-Origin": "*"})
                    return
                response = route.fetch()
                assert response.status == 206, response.status
                totals.add(int(response.headers["content-range"].split("/")[-1]))
                sizes.append(int(response.headers["content-length"]))
                reads.append(byte_range)
                if truncate and not interrupted:
                    interrupted.append(byte_range)
                    # A successful HTTP response can still end before all the requested bytes arrive.
                    route.fulfill(response=response, body=response.body()[:-1],
                                  headers={**response.headers, "content-length": str(sizes[-1] - 1)})
                    return
                route.fulfill(response=response)

            route_pattern = f"http://{ctx['s3_host']}/**"
            page.route(route_pattern, storage)
            modal = page.get_by_test_id("pdf-reader-modal")
            with page.expect_response("**/api/v1/playback/session") as opening:
                page.get_by_test_id(f"book-card-{title}").last.click()
            assert opening.value.json()["delivery"] == "s3_direct"
            wait_until(lambda: page.wait_for_timeout(30) or failed, 6, "failed storage range", interval_s=0)
            alert = modal.get_by_role("alert")
            # The reader gives up on silent storage after 10 s. These failures must show before that.
            expect(alert).to_be_visible(timeout=9_000)
            assert "http" not in alert.inner_text() and "token" not in alert.inner_text()
            if title == "Soundings":
                capture(page, modal, "pdf-storage-retry")
            with page.expect_response("**/api/v1/playback/session") as retry:
                alert.get_by_role("button", name="Retry").press("Enter")
            assert retry.value.ok and retry.value.json()["delivery"] == "s3_direct"
            expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{title} - Page 2")
            expect(alert).to_have_count(0)
            truncate = True
            page.get_by_test_id("pdf-next-btn").click()
            expect(alert).to_be_visible(timeout=9_000)
            assert len(interrupted) == 1
            with page.expect_response("**/api/v1/playback/session") as reopened:
                alert.get_by_role("button", name="Retry").click()
            assert reopened.value.ok and reopened.value.json()["delivery"] == "s3_direct"
            expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{title} - Page 3")
            page.get_by_test_id("close-pdf-btn").click()
            page.unroute(route_pattern, storage)
            assert failed[0] in reads and reads.count(interrupted[0]) >= 2 and not streams
            total, = totals
            assert sum(sizes) < total, (sizes, total)
            print(f"[ok] {title} recovered from a 503 at page 2 and a short read at page 3 "
                  f"in {len(reads)} direct MinIO ranges, {sum(sizes)} of {total} bytes")

            # A fresh read measures just the pages needed by the navigation dialog.
            sizes.clear()
            page.route(route_pattern, storage)
            page.get_by_test_id(f"book-card-{title}").last.click()
            expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{title} - Page 3")
            page.get_by_role("button", name="Go to page or section").click()
            contents = page.get_by_test_id("pdf-contents")
            if title == "Bathymetry":
                contents.get_by_role("button", name="Harbor", exact=True).click()
                expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{title} - Page 7")
                page.get_by_role("button", name="Go to page or section").click()
                contents.get_by_role("radio", name="Pages", exact=True).click()
                jump = 9
            else:
                # A document with no outline opens at thumbnails directly.
                jump = 5
            expect_previews(page, contents)
            contents.get_by_role("button", name=f"Page {jump}", exact=True).click()
            expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{title} - Page {jump}")
            assert 0 < sum(sizes) < total, (sizes, total)
            print(f"[ok] {title} navigation reached page {jump} in {sum(sizes)} of {total} bytes")
            page.get_by_test_id("close-pdf-btn").click()
            page.unroute(route_pattern, storage)

            # Leave the first document range unanswered, then close the reader.
            pending = []

            def stall(route):
                if route.request.headers.get("range") in (None, "bytes=0-0"):
                    route.continue_()
                else:
                    pending.append(route)

            page.route(route_pattern, stall)
            page.get_by_test_id(f"book-card-{title}").last.click()
            wait_until(lambda: page.wait_for_timeout(20) or pending, 6, "pending document range", interval_s=0)
            with page.expect_event("requestfailed", predicate=lambda req: req == pending[0].request, timeout=5000):
                page.get_by_test_id("close-pdf-btn").click()
            for route in pending:
                route.abort()
            page.unroute(route_pattern, stall)
            expect(modal).to_have_count(0)
            print(f"[ok] Closing {title} cancelled the pending MinIO read")

            # Leave a fresh request unanswered until the reader itself gives up.
            pending.clear()
            page.route(route_pattern, lambda route: pending.append(route))
            page.get_by_test_id(f"book-card-{title}").last.click()
            wait_until(lambda: page.wait_for_timeout(20) or pending, 6, "stalled read", interval_s=0)
            with page.expect_event("requestfailed", predicate=lambda req: req == pending[0].request, timeout=40_000):
                expect(alert).to_be_visible(timeout=40_000)
            assert len(pending) == 1
            pending[0].abort()
            page.unroute(route_pattern)
            page.get_by_test_id("close-pdf-btn").click()
            wait_until(lambda: page.wait_for_timeout(20) or not page.workers, 5, "PDF worker exit", interval_s=0)
            print(f"[ok] {title} stopped a silent storage request and released the PDF worker")
        assert not streams
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(with_outline, pdf_item, navigation)
    run_media_test(with_outline, pdf_item, navigation, webkit=True)
    run_media_test(library, pdf_item, page_sizing)
    run_media_test(library, pdf_item, page_sizing, webkit=True)
    run_media_test(library, pdf_item, offline_pdf)
    run_remote(interrupted_storage, fixture=raw_library, prepare_items=lambda api: pdf_item(api, "Soundings"))
