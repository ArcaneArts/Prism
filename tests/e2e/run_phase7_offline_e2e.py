"""Offline previews, local sync and delayed replies must respect device ownership."""

from playwright.sync_api import expect

from run_phase6_web_e2e import ADMIN_PASSWORD, audio, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture


SONGS = ["Private Song", "Second Song"]


def library(media):
    for index, title in enumerate(SONGS, 1):
        tags = {"artist": "Orchid Hall", "album": "Night", "track": str(index), "title": title}
        audio(media / "Music" / "Orchid Hall" / "Night" / f"{index:02} {title}.mp3", 4, index * 330, tags=tags)


def prepare(api):
    songs = [wait_until(lambda: listen_item(api, "track", title), 120, title)["id"] for title in SONGS]
    playlist = api("POST", "/api/v1/playlists", {"name": "On the bus", "kind": "manual"})["playlist"]["id"]
    api("POST", f"/api/v1/playlists/{playlist}/items", {"item_ids": songs})
    api("POST", "/api/v1/me/profiles", {
        "name": "Young reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
    })
    return playlist, songs


def switch_to_main(page):
    page.get_by_test_id("profile-switcher-btn").click()
    page.get_by_test_id("profile-option-main").click()
    page.get_by_test_id("profile-password-input").fill(ADMIN_PASSWORD)
    page.get_by_test_id("profile-unlock-submit").click()
    expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "main")


def switched_sync(ctx):
    browser, page, token = sign_in(ctx, "desktop-sync", init_script="""{
        window.vaultWrites = [];
        window.__PRISM_PLATFORM__ = {
            runtime: "desktop",
            getSecret: async () => null,
            setSecret: async () => {},
            deleteSecret: async () => {},
            downloadOfflineDecrypted: async () => { window.vaultWrites.push("download"); },
            removeOfflineCopy: async id => { window.vaultWrites.push(id); }
        };
    }""")
    try:
        switcher = page.get_by_test_id("profile-switcher-btn")
        switcher.click()
        page.get_by_test_id("profile-option-Young reader").click()
        expect(switcher).to_have_attribute("data-active-profile", "Young reader")
        go(page, "settings", "offline")
        page.get_by_test_id("offline-register-this").click()
        expect(page.get_by_test_id("offline-space-summary")).to_contain_text("0 files planned")
        device = page.evaluate("""() => {
            const id = localStorage.getItem("prism_offline_device_id");
            const worker = JSON.parse(localStorage.getItem("prism_session_v1")).workerId ?? "worker";
            window.testManifest = "prism_offline_vault:" + worker + ":" + id;
            localStorage.setItem(window.testManifest, JSON.stringify([
                {mediaFileId:"old", sourceObjectId:"reader-copy", bytes:256}
            ]));
            return id;
        }""")
        endpoint = f"**/offline/plan?device_id={device}"
        reports = []
        pending = []
        page.on("request", lambda req: reports.append(req) if req.url.endswith(f"/{device}/report") else None)
        page.route(endpoint, lambda route: pending.append((route, route.fetch())), times=1)
        sync = page.get_by_test_id("offline-sync-now")
        sync.click()
        wait_until(lambda: page.wait_for_timeout(20) or pending, 5, "held sync plan", interval_s=0)
        route, response = pending[0]
        assert response.ok and response.json()["files"] == []
        switch_to_main(page)
        with page.expect_response(endpoint):
            route.fulfill(response=response)
        go(page, "settings", "offline")
        page.get_by_test_id(f"offline-device-row-{device}").click()
        expect(page.get_by_test_id("offline-space-summary")).to_contain_text("0 files planned")
        assert not page.evaluate("window.vaultWrites"), "late plan removed another profile's saved book"
        assert not reports, "late sync reported under the new profile"
        expect(sync).to_have_count(0)
        expect(page.get_by_test_id("offline-other-profile")).to_be_visible()
        assert page.evaluate("JSON.parse(localStorage.getItem(window.testManifest)).length") == 1
        assert ctx["api"]("GET", f"/api/v1/offline/plan?device_id={device}", token=token, raw=True)[0] == 404
        switcher.click()
        page.get_by_test_id("profile-option-Young reader").click()
        expect(switcher).to_have_attribute("data-active-profile", "Young reader")
        go(page, "settings", "offline")
        for bad in ({"device_id": "different"}, {"total_bytes": 256}):
            def bad_plan(route):
                reply = route.fetch()
                route.fulfill(response=reply, json={**reply.json(), **bad})

            page.route(endpoint, bad_plan, times=1)
            with page.expect_response(endpoint):
                sync.click()
            expect(sync).to_be_enabled()
            assert not page.evaluate("window.vaultWrites"), f"applied inconsistent plan {bad}"
            assert not reports
            expect(page.get_by_test_id("offline-sync-error")).to_contain_text("invalid offline plan")
            assert page.evaluate("JSON.parse(localStorage.getItem(window.testManifest)).length") == 1
        print("[ok] A different device ID and a missing row both left the desktop copy and report intact")
        with page.expect_response(f"**/{device}/report") as report:
            sync.click()
        assert report.value.ok and page.evaluate("window.vaultWrites") == ["reader-copy"]
        print("[ok] A stale sync made no vault writes or reports. Only the registered profile could sync again")
        go(page, "settings", "general")
        page.evaluate("""() => {
            window.nativeWrites = [];
            window.__PRISM_PLATFORM__.offlineSync = {
                status: async () => {
                    if (window.holdStatus) await new Promise(resolve => { window.releaseStatus = resolve; });
                    return {deviceId:null, enabled:false, wifiOnly:true, chargingOnly:false};
                },
                configure: async () => { window.nativeWrites.push("configure"); },
                runNow: async () => { window.nativeWrites.push("run"); }
            };
        }""")
        go(page, "settings", "offline")
        toggle = page.get_by_test_id("offline-background-toggle")
        expect(toggle).to_be_visible()
        page.evaluate("window.holdStatus = true")
        toggle.click()
        page.wait_for_function("!!window.releaseStatus")
        switch_to_main(page)
        page.evaluate("window.releaseStatus()")
        go(page, "settings", "offline")
        expect(page.get_by_test_id("offline-other-profile")).to_be_visible()
        expect(toggle).to_have_count(0)
        assert not page.evaluate("window.nativeWrites"), "late status changed another profile's sync settings"
        print("[ok] A delayed phone status could not enable background sync after leaving the owning profile")
    finally:
        browser.close()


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
    switched_sync(ctx)


if __name__ == "__main__":
    run_media_test(library, prepare, private_plan)
