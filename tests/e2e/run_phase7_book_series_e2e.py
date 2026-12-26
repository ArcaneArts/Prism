"""Read → Progress opens the next volume independently of the Read home window."""

import json
import time

from playwright.sync_api import expect

from run_phase3_web_e2e import make_epub
from run_phase6_web_e2e import audio, go, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture


BOOK_COUNT = 101
SPOKEN = "The Long Walk"


def library(media):
    for i in range(BOOK_COUNT):
        title = f"Trail {i:03}"
        make_epub(media / "Books" / f"{title}.epub", title, (f"Paths {i:03}", 1),
                  [("The ridge", f"The trail marker reads {title}.")])
    folder = media / "Audiobooks" / SPOKEN
    audio(folder / "01 - The bridge.mp3", 24, 440, tags={
        "album": SPOKEN, "title": "The bridge", "artist": "Orchid Hall", "genre": "Audiobook", "track": "1",
    })
    (folder / "metadata.json").write_text(json.dumps({"title": SPOKEN, "series": "Roaming", "seriesIndex": 2}))


def prepare(api):
    def indexed():
        rows = api("GET", "/api/v1/me/series-progress")
        if len(rows) == BOOK_COUNT + 1:
            return rows

    rows = wait_until(indexed, 90, "ebook and audiobook series")
    listed = {book["id"] for book in api("GET", "/api/v1/read/home")["all_books"]}
    assert len(listed) == 100
    older = next(row for row in rows if row["kind"] == "ebook" and row["next_item_id"] not in listed)
    spoken = next(row for row in rows if row["kind"] == "audiobook")
    assert spoken["next_item_title"] == SPOKEN
    return older, spoken


def delayed_actions(ctx, spoken):
    ctx["api"]("POST", "/api/v1/me/profiles", {
        "name": "Rated only", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
    })
    browser, page, _ = sign_in(ctx, "series-cancel")
    try:
        url = f"**/api/v1/items/{spoken['next_item_id']}"
        sessions = []
        page.on("request", lambda req: sessions.append(req) if req.url.endswith("/playback/session") else None)
        go(page, "read", "progress")
        for change in ("leave", "switch"):
            pending = []
            page.route(url, lambda route: pending.append((route, route.fetch())), times=1)
            button = page.get_by_test_id("series-next-" + spoken["series_name"])
            button.click()
            expect(button).to_be_disabled()
            wait_until(lambda: page.wait_for_timeout(20) or pending, 5, "delayed series lookup", interval_s=0)
            route, response = pending[0]
            assert response.ok
            if change == "leave":
                go(page, "watch")
                expect(page.get_by_test_id("series-progress")).to_have_count(0)
            else:
                switcher = page.get_by_test_id("profile-switcher-btn")
                switcher.click()
                page.get_by_test_id("profile-option-Rated only").click()
                expect(switcher).to_have_attribute("data-active-profile", "Rated only")
            with page.expect_response(url):
                route.fulfill(response=response)
            go(page, "read", "progress")
            if change == "leave":
                expect(button).to_be_enabled()
            else:
                expect(page.get_by_test_id("series-progress")).to_contain_text("No series yet.")
            expect(page.get_by_test_id("mini-player")).to_have_count(0)
            assert not sessions
        print("[ok] Delayed volume lookups started no audio after leaving Progress or changing profile")
    finally:
        browser.close()


def exercise(ctx, items):
    book, spoken = items
    browser, page, _ = sign_in(ctx, "series-next", touch=True)
    try:
        go(page, "read", "progress")
        next_book = page.get_by_test_id("series-next-" + book["series_name"])
        next_audio = page.get_by_test_id("series-next-" + spoken["series_name"])
        expect(next_book).to_be_visible()
        expect(next_audio).to_be_visible()
        enabled = (next_book.is_enabled(), next_audio.is_enabled())
        assert all(enabled), f"Next enabled for older EPUB and audiobook: {enabled}"
        capture(page, page.get_by_test_id("series-" + spoken["series_name"]), "next-audiobook")
        url = f"**/api/v1/items/{book['next_item_id']}"
        page.route(url, lambda route: route.fulfill(status=503, json={"message": "Volume temporarily offline"}), times=1)
        next_book.press("Enter")
        expect(page.get_by_text("Volume temporarily offline", exact=True)).to_be_visible()
        expect(page.get_by_test_id("epub-reader-modal")).to_have_count(0)
        expect(next_book).to_be_focused()
        page.keyboard.press("Enter")
        expect(page.get_by_test_id("epub-content-viewport")).to_contain_text(
            "The trail marker reads " + book["next_item_title"])
        page.get_by_test_id("close-epub-btn").click()
        print("[ok] Keyboard Next opened an indexed EPUB outside the 100-book home response")

        item = spoken["next_item_id"]
        ctx["api"]("PUT", f"/api/v1/progress/{item}", {"position_ms": 5250, "percent_complete": 5.25 / 24})
        page.set_viewport_size({"width": 390, "height": 844})
        next_audio.scroll_into_view_if_needed()
        assert next_audio.bounding_box()["height"] >= 32
        began = time.monotonic()
        with page.expect_response("**/api/v1/playback/session") as session:
            next_audio.tap()
        assert session.value.ok and session.value.request.post_data_json["item_id"] == item
        expect(page.get_by_test_id("mini-player-title")).to_have_text(SPOKEN)
        playing = page.get_by_test_id("prism-audio-element")
        assert session.value.request.post_data_json["start_position_ms"] == 5250
        page.wait_for_function("a => !a.paused && a.readyState >= 2 && a.currentTime > 5.3",
                               arg=playing.element_handle(), timeout=30_000)
        position = playing.evaluate("a => a.currentTime")
        assert 5.25 <= position < 5.35 + time.monotonic() - began, position
        page.get_by_test_id("mini-player-toggle").click()
        print(f"[ok] Next resumed the audiobook at {position:.3f} s after another client saved 5.250 s")
    finally:
        browser.close()
    delayed_actions(ctx, spoken)


if __name__ == "__main__":
    run_media_test(library, prepare, exercise)
