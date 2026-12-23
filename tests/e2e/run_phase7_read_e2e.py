"""Private reading state on a title shared by two profiles of the same account."""

from pathlib import Path

from playwright.sync_api import expect

from run_phase3_web_e2e import SELECT_TEXT_JS, make_epub
from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test


TITLE = "Sea Glass"
TEXT = "We found the shells at low tide."


def library(media):
    make_epub(media / "Books" / f"{TITLE}.epub", TITLE, None, [("The beach", TEXT)])


def prepare(api):
    return wait_until(lambda: next((b["id"] for b in api("GET", "/api/v1/read/home")["all_books"]
                                   if b["title"] == TITLE), None), 30, "indexed EPUB")


def open_notes(page, item):
    go(page, "read", "library")
    with page.expect_response(f"**/items/{item}/annotations") as initial:
        page.get_by_test_id(f"book-card-{TITLE}").last.click()
    expect(page.get_by_test_id("epub-content-viewport")).to_contain_text(TEXT)
    page.get_by_test_id("epub-annotations-btn").click()
    expect(page.get_by_test_id("annotations-panel")).to_be_visible()
    return initial.value.json()["annotations"]


def note(page, selection, text):
    assert page.evaluate(SELECT_TEXT_JS, ['[data-testid="epub-content-viewport"]', selection])
    page.get_by_test_id("epub-add-note-btn").click()
    page.get_by_test_id("annotation-note-input").fill(text)
    page.get_by_test_id("annotation-note-save").click()
    expect(page.get_by_test_id("annotation-note")).to_have_text(text)


def private_notes(ctx, item):
    api = ctx["api"]
    api("POST", "/api/v1/me/profiles", {
        "name": "Reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
    })
    first, main, _ = sign_in(ctx, "reader-main")
    second, tablet, _ = sign_in(ctx, "reader-tablet")
    try:
        assert open_notes(main, item) == []
        note(main, "found the shells", "Private main note")
        initial = open_notes(tablet, item)
        assert [row["note_markdown"] for row in initial] == ["Private main note"]
        expect(tablet.get_by_test_id("annotation-note")).to_have_text("Private main note")
        tablet.get_by_test_id("close-epub-btn").click()
        tablet.get_by_test_id("profile-switcher-btn").click()
        tablet.get_by_test_id("profile-option-Reader").click()
        expect(tablet.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Reader")
        assert open_notes(tablet, item) == []
        expect(tablet.get_by_test_id("annotation-note")).to_have_count(0)
        note(tablet, "low tide", "Private kids note")
        tablet.reload(wait_until="networkidle")
        expect(tablet.get_by_test_id("epub-content-viewport")).to_contain_text(TEXT)
        tablet.get_by_test_id("epub-annotations-btn").click()
        for page, own, hidden in [(tablet, "Private kids note", "Private main note"),
                                  (main, "Private main note", "Private kids note")]:
            expect(page.get_by_test_id("annotation-note")).to_have_text(own)
            with page.expect_download() as export:
                page.get_by_test_id("annotations-export-md").click()
            text = Path(export.value.path()).read_text()
            assert own in text and hidden not in text
        print("[ok] Two readers synced a note, then kept separate highlights and exports after switching and reloading")

        main.get_by_test_id("close-epub-btn").click()

        def open_profiles(width):
            main.set_viewport_size({"width": width, "height": 844})
            container = main.locator("header" if width == 390 else "aside")
            container.get_by_test_id("profile-switcher-btn").click()
            main.get_by_test_id("manage-profiles-btn").click()

        remove = main.get_by_test_id("delete-profile-Reader")
        confirm = main.get_by_test_id("delete-profile-confirm")
        open_profiles(390)
        deletions = []
        main.on("request", lambda req: deletions.append(req) if req.method == "DELETE" and "/profiles/" in req.url else None)
        remove.click()
        expect(confirm).to_be_visible()
        warning = main.get_by_role("dialog", name="Delete profile?")
        expect(warning).to_contain_text("Reader")
        expect(warning).to_contain_text("permanently removes")
        expect(main.get_by_role("button", name="Cancel", exact=True)).to_be_focused()
        main.keyboard.press("Escape")
        expect(remove).to_be_visible()
        assert not deletions
        main.get_by_test_id("close-profiles-dialog").click()
        open_profiles(1280)
        remove.click()
        main.route("**/api/v1/me/profiles/*", lambda route: route.fulfill(status=503, body="unavailable"), times=1)
        confirm.click()
        expect(main.get_by_test_id("delete-profile-error")).to_be_visible()
        assert len(deletions) == 1
        confirm.click()
        expect(main.get_by_test_id("profiles-dialog")).to_be_visible()
        expect(remove).to_have_count(0)
        assert len(deletions) == 2
        remaining = api("GET", f"/api/v1/items/{item}/annotations")["annotations"]
        assert [row["note_markdown"] for row in remaining] == ["Private main note"]
        print("[ok] Cancel kept the profile, 503 allowed retry, confirmed deletion left only the main reader's note")
    finally:
        first.close()
        second.close()


if __name__ == "__main__":
    run_media_test(library, prepare, private_notes)
