"""Read and annotate a PDF across a disconnection and a second browser."""

from pathlib import Path

from playwright.sync_api import expect

from run_phase3_web_e2e import SELECT_TEXT_JS, make_pdf
from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test

TITLE = "Coastal Survey"


def library(media):
    make_pdf(media / "Books" / f"{TITLE}.pdf", TITLE, 4)


def prepare(api):
    return wait_until(lambda: next((b["id"] for b in api("GET", "/api/v1/read/home")["all_books"]
                                   if b["title"] == TITLE), None), 30, "indexed PDF")


def reading_page(page, number):
    expect(page.get_by_test_id("pdf-page-indicator")).to_have_text(f"Page {number} of 4")
    expect(page.get_by_test_id("pdf-text-layer")).to_contain_text(f"{TITLE} - Page {number}")


def open_library(page):
    page.set_viewport_size({"width": 1080, "height": 540})
    go(page, "read", "library")
    card = page.get_by_test_id(f"book-card-{TITLE}").last
    card.wait_for()
    return card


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
            .some(q => q.req.ebook_locator?.page_number === 2 && q.req.ebook_locator.scroll_pct !== 0.5)""",
            timeout=4000)
        first.set_offline(False)
        wait_until(lambda: page.wait_for_timeout(30) or len(api("GET", path + "/annotations")["annotations"]) == 2,
                   8, "both annotations", interval_s=0)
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
        other.wait_for_function("el => Math.abs(el.scrollTop - 320) <= 2", arg=other_pane.element_handle(), timeout=4000)
        expect(other.get_by_test_id("pdf-bookmark-btn")).to_have_attribute("data-bookmarked", "true")
        # Zoom and temporary changes to the available space must not overwrite the saved spot.
        other.get_by_role("button", name="Zoom in", exact=True).click()

        def check_zoomed_position():
            other.wait_for_function("""({el, height, offset}) => {
                const zoomed = el.firstElementChild.offsetHeight;
                return zoomed > height && Math.abs(el.scrollTop - offset * zoomed / height) <= 2;
            }""", arg={"el": other_pane.element_handle(), "height": height, "offset": offset}, timeout=4000)

        check_zoomed_position()
        other.set_viewport_size({"width": 1080, "height": 1500})
        other.wait_for_function("el => el.scrollTop === 0", arg=other_pane.element_handle(), timeout=4000)
        other.set_viewport_size({"width": 1080, "height": 540})
        check_zoomed_position()
        other.get_by_test_id("pdf-annotations-btn").click()
        expect(other.get_by_test_id("annotation-note")).to_have_text("Second sounding")
        assert kept()["client_updated_at"] == stored["client_updated_at"], "Reopening wrote over progress"
        jump = other.locator('[data-kind="highlight"]').get_by_test_id("annotation-jump")
        jump.press("Enter")
        mark = other.get_by_test_id(f"pdf-highlight-{highlight['id']}").locator(":scope > div").first
        expect(mark).to_be_in_viewport(timeout=2000)
        other.get_by_test_id("annotations-close").click()
        # A second offline edit on the first browser must not rewind a later page turn.
        first.set_offline(True)
        pane.evaluate("el => { el.scrollTop = 110; }")
        page.wait_for_function("""() => JSON.parse(localStorage.getItem('prism_progress_queue_v1') || '[]')
            .some(q => q.req.ebook_locator?.page_number === 2 && q.req.ebook_locator.scroll_pct < 0.30)""",
            timeout=4000)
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


if __name__ == "__main__":
    run_media_test(library, prepare, offline_pdf)
