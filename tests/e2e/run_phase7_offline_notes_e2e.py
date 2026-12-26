"""A disconnected reader can write, export and replay private notes."""

from pathlib import Path

from playwright.sync_api import expect

from run_phase3_web_e2e import SELECT_TEXT_JS
from run_phase6_web_e2e import ADMIN_PASSWORD, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture
from run_phase7_read_e2e import library, note, open_notes, prepare


def edit(page, text):
    page.get_by_test_id("annotation-edit").click()
    page.get_by_test_id("annotation-note-input").fill(text)
    page.get_by_test_id("annotation-note-save").click()
    expect(page.get_by_test_id("annotation-note")).to_have_text(text)


# Reconnecting has to sync a change. An open book also retries by itself every 30 s.
RECONNECT_MS = 10_000


def interrupted_changes(browser, page, api, path, row):
    endpoint = "/api/v1/annotations/" + row["id"]
    pending = page.get_by_test_id("annotations-pending")
    conflict = page.get_by_test_id("annotation-conflict")
    text = page.get_by_test_id("annotation-note")

    # Another client edits a saved note while this browser has its own draft offline.
    browser.set_offline(True)
    edit(page, "Local revision")
    expect(pending).to_be_visible()
    api("PATCH", endpoint, {"note_markdown": "Other reader"})
    browser.set_offline(False)
    expect(conflict).to_be_visible(timeout=RECONNECT_MS)
    expect(text).to_have_text("Local revision")
    assert api("GET", path)["annotations"][0]["note_markdown"] == "Other reader"
    with page.expect_download() as export:
        page.get_by_test_id("annotations-export-md").click()
    assert "Local revision" in Path(export.value.path()).read_text()
    page.reload(wait_until="networkidle")
    page.get_by_test_id("epub-annotations-btn").click()
    expect(conflict).to_be_visible()
    expect(text).to_have_text("Local revision")
    conflict.get_by_text("Use synced version").click()
    capture(page, page.get_by_test_id("annotations-panel"), "offline-note-conflict")
    conflict.get_by_text("Cancel").click()
    expect(text).to_have_text("Local revision")
    conflict.get_by_text("Use synced version").press("Enter")
    conflict.get_by_text("Discard local change").press("Enter")
    expect(text).to_have_text("Other reader")
    expect(conflict).to_have_count(0)
    print("[ok] A stale edit survived reload and export until explicit discard, keeping the other reader’s revision")

    def lose_change(route):
        reply = route.fetch()
        assert reply.ok
        changes.append((route.request.method, reply.status))
        route.abort("failed")

    for method, status in [("PATCH", 200), ("DELETE", 204)]:
        changes = []
        browser.set_offline(True)
        if method == "PATCH":
            edit(page, "Final text")
        else:
            page.get_by_test_id("annotation-delete").click()
            expect(text).to_have_count(0)
        expect(pending).to_be_visible()
        page.route("**" + endpoint + "*", lose_change, times=1)
        browser.set_offline(False)
        wait_until(lambda: page.wait_for_timeout(20) or changes, RECONNECT_MS / 1000, method, interval_s=0, exact=True)
        assert changes == [(method, status)]
        # The event socket may already have reconnected. Focus also retries the draft.
        page.evaluate("window.dispatchEvent(new Event('focus'))")
        expect(pending).to_have_count(0, timeout=RECONNECT_MS)
        expect(conflict).to_have_count(0)
        rows = api("GET", path)["annotations"]
        if method == "PATCH":
            assert [r["note_markdown"] for r in rows] == ["Final text"]
            expect(text).to_have_text("Final text")
        else:
            assert not rows
            expect(text).to_have_count(0)
    print("[ok] Offline edits and deletes reconciled lost replies against the live worker")

    browser.set_offline(True)
    assert page.evaluate(SELECT_TEXT_JS, ['[data-testid="epub-content-viewport"]', "at low tide"])
    page.get_by_test_id("epub-add-note-btn").click()
    page.get_by_test_id("annotation-note-input").fill("Still typing at reconnect")
    expect(pending).to_be_visible()
    browser.set_offline(False)
    expect(pending).to_have_count(0, timeout=RECONNECT_MS)
    page.get_by_test_id("annotation-note-save").click()
    expect(text).to_have_text("Still typing at reconnect")
    expect(conflict).to_have_count(0)
    assert api("GET", path)["annotations"][0]["note_markdown"] == "Still typing at reconnect"
    print("[ok] Reconnecting with the editor open preserved typing and saved against the acknowledged highlight")

    current = api("GET", path)["annotations"][0]
    page.get_by_test_id("annotation-edit").click()
    page.get_by_test_id("annotation-note-input").fill("Edited here")
    with page.expect_response("**" + path + "?since=*"):
        api("PATCH", "/api/v1/annotations/" + current["id"], {"note_markdown": "Edited elsewhere"})
    expect(page.get_by_test_id("annotation-" + current["id"])).to_have_attribute("data-note", "Edited elsewhere")
    page.get_by_test_id("annotation-note-save").click()
    expect(conflict).to_be_visible()
    expect(text).to_have_text("Edited here")
    assert api("GET", path)["annotations"][0]["note_markdown"] == "Edited elsewhere"
    print("[ok] A live update during editing could not replace typed text or overwrite a newer revision")


def revoked(ctx, item):
    api = ctx["api"]
    user = api("POST", "/api/v1/admin/users", {
        "username": "ferry", "display_name": "Reader", "password": ADMIN_PASSWORD, "is_admin": False,
    })
    grants = f"/api/v1/admin/users/{user['id']}/permissions"
    allow = {"permissions": [{
        "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]}
    api("PUT", grants, allow)
    browser, page, token = sign_in(ctx, "offline-member", username="ferry")
    path = f"/api/v1/items/{item}/annotations"
    try:
        assert open_notes(page, item) == []
        browser.set_offline(True)
        note(page, "low tide", "Member draft")
        api("PUT", grants, {"permissions": []})
        with page.expect_response(lambda r: r.url.endswith(path) and r.request.method == "POST") as attempt:
            browser.set_offline(False)
        assert attempt.value.status == 404
        page.evaluate("window.dispatchEvent(new Event('focus'))")
        expect(page.get_by_test_id("annotation-note")).to_have_count(0)
        expect(page.get_by_test_id("annotations-export-md")).to_be_disabled()
        api("PUT", grants, allow)
        assert api("GET", path, token=token)["annotations"] == []
        page.evaluate("window.dispatchEvent(new Event('focus'))")
        expect(page.get_by_test_id("annotation-note")).to_have_text("Member draft")
        print("[ok] Revoking the library blocked replay and local export. Restoring access recovered the draft")
    finally:
        browser.close()


def exercise(ctx, item):
    api = ctx["api"]
    api("POST", "/api/v1/me/profiles", {
        "name": "Reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
    })
    path = f"/api/v1/items/{item}/annotations"
    browser, page, token = sign_in(ctx, "offline-reader")
    try:
        assert open_notes(page, item) == []
        browser.set_offline(True)
        note(page, "found the shells", "Written on the ferry")
        expect(page.get_by_test_id("annotations-pending")).to_be_visible()
        with page.expect_download() as export:
            page.get_by_test_id("annotations-export-md").click()
        assert "Written on the ferry" in Path(export.value.path()).read_text()
        assert not api("GET", path)["annotations"]
        print("[ok] An offline EPUB highlight and note appeared in local Markdown before any worker write")

        # Keep only annotation writes offline while the reader switches profiles.
        def unavailable(route):
            if route.request.method == "POST":
                route.abort("internetdisconnected")
            else:
                route.continue_()

        page.route("**" + path, unavailable)
        browser.set_offline(False)
        page.get_by_test_id("close-epub-btn").click()
        switcher = page.get_by_test_id("profile-switcher-btn")
        switcher.click()
        page.get_by_test_id("profile-option-Reader").click()
        expect(switcher).to_have_attribute("data-active-profile", "Reader")
        page.unroute("**" + path, unavailable)
        page.reload(wait_until="networkidle")
        expect(switcher).to_have_attribute("data-active-profile", "Reader")
        assert open_notes(page, item) == []
        expect(page.get_by_test_id("annotation-note")).to_have_count(0)
        expect(page.get_by_test_id("annotations-pending")).to_have_count(0)
        assert not api("GET", path, token=token)["annotations"]
        assert not api("GET", path)["annotations"]
        page.get_by_test_id("close-epub-btn").click()

        # The worker saves the replay but the response is lost. A second replay must not duplicate it.
        posted = []

        def lose_reply(route):
            if route.request.method != "POST":
                route.continue_()
                return
            reply = route.fetch()
            assert reply.ok
            posted.append(reply.json()["id"])
            if len(posted) == 1:
                route.abort("failed")
            else:
                route.fulfill(response=reply)

        page.route("**" + path, lose_reply)
        switcher.click()
        page.get_by_test_id("profile-option-main").click()
        page.get_by_test_id("profile-password-input").fill(ADMIN_PASSWORD)
        page.get_by_test_id("profile-unlock-submit").click()
        expect(switcher).to_have_attribute("data-active-profile", "main")
        wait_until(lambda: page.wait_for_timeout(20) or posted, 6, "first replay", interval_s=0)
        page.reload(wait_until="networkidle")
        wait_until(lambda: page.wait_for_timeout(20) or len(posted) >= 2, 6, "second replay", interval_s=0)
        page.unroute("**" + path, lose_reply)
        assert len(set(posted)) == 1
        saved = api("GET", path)["annotations"]
        assert [row["note_markdown"] for row in saved] == ["Written on the ferry"]
        assert saved[0]["id"] == posted[0]
        assert len(open_notes(page, item)) == 1
        expect(page.get_by_test_id("annotations-pending")).to_have_count(0)
        print("[ok] Profile switch and reload kept the draft private. A lost reply left exactly one note")
        interrupted_changes(browser, page, api, path, saved[0])
    finally:
        browser.close()
    revoked(ctx, item)


if __name__ == "__main__":
    run_media_test(library, prepare, exercise)
