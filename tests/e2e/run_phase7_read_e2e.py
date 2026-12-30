"""Private reading state on a title shared by two profiles of the same account."""

from pathlib import Path

from playwright.sync_api import expect

from run_phase3_web_e2e import SELECT_TEXT_JS, make_epub
from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test


TITLE = "Sea Glass"
TEXT = "We found the shells at low tide."


def library(media):
    make_epub(media / "Books" / f"{TITLE}.epub", TITLE, ("Tide Pools", 1.0), [("The beach", TEXT)])


def prepare(api):
    return wait_until(lambda: next((b["id"] for b in api("GET", "/api/v1/read/home")["all_books"]
                                   if b["title"] == TITLE), None), 120, "indexed EPUB")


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


def restricted_series(ctx):
    ctx["api"]("POST", "/api/v1/me/profiles", {
        "name": "Rated only", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
    })
    browser, page, _ = sign_in(ctx, "rated-reader")
    try:
        go(page, "read", "progress")
        row = page.get_by_test_id("series-Tide Pools")
        expect(row).to_contain_text(TITLE)
        expect(row).to_have_attribute("data-total", "1")
        page.get_by_test_id("profile-switcher-btn").click()
        page.get_by_test_id("profile-option-Rated only").click()
        expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Rated only")
        go(page, "read", "progress")
        expect(page.get_by_test_id("series-progress")).to_contain_text("No series yet.")
        expect(row).to_have_count(0)
        print("[ok] Read hid the unrated series, count and next book when switching profiles")
    finally:
        browser.close()


def create_shelf(page, *, can_edit):
    go(page, "read", "library")
    chip = page.get_by_test_id("shelf-chip-Favorites")
    page.get_by_test_id("new-shelf-open").click()
    page.get_by_test_id("new-shelf-name").fill("Favorites")
    with page.expect_response(lambda res: res.url.endswith("/bookshelves") and res.request.method == "POST") as saved:
        page.get_by_test_id("create-shelf-btn").click()
    assert saved.value.status == 201
    expect(chip).to_have_attribute("data-count", "0")
    page.get_by_test_id("shelf-chip-all").click()
    grid = page.get_by_test_id("books-grid")
    card = grid.locator("[data-card-text]").filter(has=page.get_by_test_id(f"book-card-{TITLE}"))
    expect(card.get_by_text("EPUB", exact=True)).to_have_count(1)
    expect(card.locator('[aria-haspopup="menu"]')).to_have_count(1)
    more = card.get_by_role("button", name=f"More for {TITLE}", exact=True)
    more.press("Enter")
    option = page.get_by_test_id("shelf-option-Favorites")
    expect(option).to_be_focused()
    expect(page.get_by_test_id("epub-content-viewport")).to_have_count(0)
    for action in ("title-menu-edit", "title-menu-fix"):
        if can_edit:
            expect(page.get_by_test_id(action)).to_be_visible()
        else:
            expect(page.get_by_test_id(action)).to_have_count(0)
    page.keyboard.press("Enter")
    expect(chip).to_have_attribute("data-count", "1")
    if not can_edit:
        # Leave the reader's shelf empty so we can check the main profile's copy independently.
        chip.click()
        more.click()
        page.get_by_test_id(f"shelf-remove-{TITLE}").click()
        expect(chip).to_have_attribute("data-count", "0")
        expect(page.get_by_test_id("shelf-empty")).to_be_visible()
        page.get_by_test_id("shelf-chip-all").click()
    return saved.value.json()["id"]


def private_notes(ctx, item):
    restricted_series(ctx)
    api = ctx["api"]
    api("POST", "/api/v1/me/profiles", {
        "name": "Reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
    })
    first, main, _ = sign_in(ctx, "reader-main")
    second, tablet, _ = sign_in(ctx, "reader-tablet")
    try:
        main_shelf = create_shelf(main, can_edit=True)
        assert open_notes(main, item) == []
        note(main, "found the shells", "Private main note")
        initial = open_notes(tablet, item)
        assert [row["note_markdown"] for row in initial] == ["Private main note"]
        expect(tablet.get_by_test_id("annotation-note")).to_have_text("Private main note")
        tablet.get_by_test_id("close-epub-btn").click()
        tablet.get_by_test_id("profile-switcher-btn").click()
        tablet.get_by_test_id("profile-option-Reader").click()
        expect(tablet.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Reader")
        with tablet.expect_response("**/api/v1/bookshelves") as listed:
            go(tablet, "read", "library")
        assert listed.value.json() == []
        expect(tablet.get_by_test_id("shelf-chip-Favorites")).to_have_count(0)
        child_shelf = create_shelf(tablet, can_edit=False)
        assert child_shelf != main_shelf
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

        expect(main.get_by_test_id("shelf-chip-Favorites")).to_have_attribute("data-count", "1")
        print("[ok] Profiles kept separate shelves with the same name and different membership")

        tablet.get_by_test_id("close-epub-btn").click()
        go(tablet, "settings", "offline")
        tablet.get_by_test_id("offline-register-this").click()
        tablet.get_by_test_id("offline-add-rule").click()
        tablet.get_by_test_id("offline-rule-kind").select_option("bookshelf")
        tablet.get_by_test_id("offline-rule-target").select_option(child_shelf)
        tablet.get_by_test_id("offline-rule-save").click()
        expect(tablet.get_by_test_id("settings-offline")).to_contain_text("books from Favorites")
        go(main, "settings", "offline")
        expect(main.get_by_test_id("settings-offline")).to_contain_text("Bookshelf unavailable")
        expect(main.get_by_test_id("settings-offline")).not_to_contain_text("Favorites")
        main.get_by_test_id("offline-add-rule").click()
        kinds = main.get_by_test_id("offline-rule-kind")
        expect(kinds).to_be_visible()
        expect(kinds.locator('option[value="bookshelf"]')).to_have_count(0)
        main.keyboard.press("Escape")
        print("[ok] The device owner configured the shelf, while main could see neither its name nor a shelf picker")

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
        expect(warning).to_contain_text("bookshelves")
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
        kept = api("GET", "/api/v1/bookshelves")
        assert [(s["id"], s["item_count"]) for s in kept] == [(main_shelf, 1)]
        remaining = api("GET", f"/api/v1/items/{item}/annotations")["annotations"]
        assert [row["note_markdown"] for row in remaining] == ["Private main note"]
        print("[ok] Cancel kept the profile, 503 allowed retry, confirmed deletion left only the main reader's note")
    finally:
        first.close()
        second.close()


if __name__ == "__main__":
    run_media_test(library, prepare, private_notes)
