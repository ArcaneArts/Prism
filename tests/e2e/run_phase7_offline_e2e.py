"""A restricted profile should see why a rule skipped items without learning their names or IDs."""

from playwright.sync_api import expect

from run_phase6_web_e2e import audio, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture


SONGS = ["Private Song", "Second Song"]


def library(media):
    for index, title in enumerate(SONGS, 1):
        tags = {"artist": "Orchid Hall", "album": "Night", "track": str(index), "title": title}
        audio(media / "Music" / "Orchid Hall" / "Night" / f"{index:02} {title}.mp3", 4, index * 330, tags=tags)


def prepare(api):
    songs = [wait_until(lambda: listen_item(api, "track", title), 30, title)["id"] for title in SONGS]
    playlist = api("POST", "/api/v1/playlists", {"name": "On the bus", "kind": "manual"})["playlist"]["id"]
    api("POST", f"/api/v1/playlists/{playlist}/items", {"item_ids": songs})
    api("POST", "/api/v1/me/profiles", {
        "name": "Young reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
    })
    return playlist, songs


def private_plan(ctx, items):
    playlist, songs = items
    browser, page, _ = sign_in(ctx, "offline-child")
    try:
        switcher = page.get_by_test_id("profile-switcher-btn")
        switcher.click()
        page.get_by_test_id("profile-option-Young reader").click()
        expect(switcher).to_have_attribute("data-active-profile", "Young reader")
        go(page, "settings", "offline")
        page.get_by_test_id("offline-register-this").click()
        page.get_by_test_id("offline-add-rule").click()
        page.get_by_test_id("offline-rule-kind").select_option("playlist")
        page.get_by_test_id("offline-rule-target").select_option(playlist)
        with page.expect_response("**/offline/plan?*") as reply:
            page.get_by_test_id("offline-rule-save").click()
        skipped = page.get_by_test_id("offline-plan-skipped")
        expect(skipped).to_be_visible()
        plan = reply.value.json()
        assert not plan["files"] and plan["total_bytes"] == 0
        assert [s["reason"] for s in plan["skipped"]] == ["restricted", "restricted"]
        assert all(value not in reply.value.text() for value in [*SONGS, *songs]), "private title or ID in plan"
        expect(skipped).to_contain_text("2 items")
        expect(skipped.get_by_text("Blocked by profile limit", exact=True)).to_have_count(1)
        for title in SONGS:
            expect(skipped).not_to_contain_text(title)
        capture(page, skipped, "restricted-offline")
        print("[ok] Two unrated tracks stayed out of downloads and the skipped rows exposed neither title nor ID")
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(library, prepare, private_plan)
