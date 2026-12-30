import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import urlparse

sys.dont_write_bytecode = True

from playwright.sync_api import expect, sync_playwright

from player_ui import MOBILE_COMMANDS
from run_phase3_web_e2e import make_pdf
from run_phase4_web_e2e import Api, go, wait_until
from run_phase6_web_e2e import ADMIN_PASSWORD, audio, listen_item, play_until, reopened_at, sign_in, start_worker, stop_worker

# For every suite that loads this file. A busy host needs longer than the usual five seconds.
expect.set_options(timeout=20_000)


def capture(page, section, name, *, at_end=False):
    shots = os.environ.get("PRISM_P7_SHOTS")
    if not shots:
        return
    output = Path(shots)
    output.mkdir(parents=True, exist_ok=True)
    original = page.viewport_size
    for width in (390, 820, 1280, 1920):
        page.set_viewport_size({"width": width, "height": 844})
        if at_end:
            # Changing the column count can unmount the last row until we scroll back down.
            page.wait_for_function("""async () => {
                await new Promise(requestAnimationFrame);
                window.scrollTo(0, document.documentElement.scrollHeight);
                await new Promise(requestAnimationFrame);
                return window.scrollY + innerHeight >= document.documentElement.scrollHeight;
            }""")
            expect(section).to_be_in_viewport()
        for theme in ("light", "dark"):
            page.emulate_media(color_scheme=theme, reduced_motion="reduce")
            section.scroll_into_view_if_needed()
            section.screenshot(path=str(output / f"{name}-{width}-{theme}.png"), animations="disabled")
    page.set_viewport_size(original)
    page.emulate_media(color_scheme="light", reduced_motion="no-preference")


def delayed_refresh(ctx):
    password = "refresh-fixture-pass"
    for username in ("first-reader", "second-reader"):
        ctx["api"]("POST", "/api/v1/admin/users", {
            "username": username, "display_name": username, "password": password, "is_admin": False,
        })
    browser_ctx, page, _ = sign_in(ctx, "rotation", "first-reader", password)
    try:
        page.add_init_script("""{
            const save = Storage.prototype.setItem;
            const read = Response.prototype.json;
            Response.prototype.json = async function() {
                const value = await read.call(this);
                if (this.url.endsWith('/api/v1/auth/refresh')) window.refreshRead = true;
                return value;
            };
            window.savedUsers = [];
            Storage.prototype.setItem = function(key, value) {
                if (key === 'prism_session_v1') window.savedUsers.push(JSON.parse(value).user?.username ?? null);
                return save.call(this, key, value);
            };
        }""")
        pending = []
        refresh = "**/api/v1/auth/refresh"
        page.route("**/api/v1/watch/home*", lambda route: route.fulfill(status=401), times=1)
        page.route(refresh, lambda route: pending.append((route, route.fetch())), times=1)
        with page.expect_request(refresh):
            page.reload()
        page.get_by_test_id("profile-switcher-btn").click()
        wait_until(lambda: page.wait_for_timeout(20) or pending, 20, "held reply", interval_s=0)
        assert len(pending) == 1 and pending[0][1].status == 200
        with page.expect_response("**/api/v1/auth/logout") as logout:
            page.get_by_test_id("sign-out-btn").press("Enter")
        assert logout.value.status == 204
        page.get_by_test_id("auth-username").fill("second-reader")
        page.get_by_test_id("auth-password").fill(password)
        page.get_by_test_id("auth-submit").click()
        page.get_by_test_id("desktop-sidebar").wait_for()
        assert not page.evaluate("Boolean(window.refreshRead)"), "refresh arrived before the second login"
        pending[0][0].fulfill(response=pending[0][1])
        page.wait_for_function("window.refreshRead")
        assert page.evaluate("window.savedUsers") == [None, "second-reader"], "old refresh wrote to the new login"
        page.reload(wait_until="networkidle")
        expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("aria-label", "Account: second-reader")
        print("[ok] Session rotation: released a real refresh after logout and a second login; only the second reader persisted")
    finally:
        browser_ctx.close()


def private_views(ctx, root):
    api = ctx["api"]
    folder = root / "private-audio"
    tags = {"artist": "Orchid Hall", "title": "Private Tone", "album": "Private Record", "track": "1"}
    audio(folder / "Music" / tags["artist"] / tags["album"] / "01 Private Tone.mp3", 40, 440, tags=tags)
    audio(folder / "Music" / tags["artist"] / tags["album"] / "02 Second Tone.mp3", 40, 660,
          tags={**tags, "title": "Second Tone", "track": "2"})
    (folder / "Books").mkdir()
    make_pdf(folder / "Books" / f"{tags['artist']}.pdf", tags["artist"], 1)
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Private audio", "driver_kind": "local_fs", "root_path_or_prefix": str(folder),
        "access_mode": "read_only", "watch_enabled": False,
    })
    api("POST", "/api/v1/admin/libraries", {
        "name": "Private records", "content_type": "mixed",
        "sources": [{"source_id": source["id"], "priority": 0, "allow_uploads": False,
                     "include_globs": [], "exclude_globs": []}],
    })
    profile = api("POST", "/api/v1/me/profiles", {
        "name": "Private profile", "avatar": None, "is_kids": False, "max_content_rating": None,
        "allow_unrated": True, "max_bitrate_bps": None, "pin": None,
    })
    password = "visitor-fixture-pass"
    api("POST", "/api/v1/admin/users", {
        "username": "visitor", "display_name": "Visitor", "password": password, "is_admin": False,
    })
    song = wait_until(lambda: listen_item(api, "track", tags["title"]), 120, "private song")
    browser_ctx, page, _ = sign_in(ctx, "private")
    switcher = page.get_by_test_id("profile-switcher-btn")
    private_profile = page.get_by_test_id("profile-option-Private profile")
    profile_page = page.get_by_test_id("my-profile-page")
    player = page.get_by_test_id("mini-player")

    def change_account(name, secret):
        switcher.click()
        page.get_by_test_id("sign-out-btn").press("Enter")
        page.get_by_test_id("auth-username").fill(name)
        page.get_by_test_id("auth-password").fill(secret)
        page.get_by_test_id("auth-submit").click()
        page.get_by_test_id("desktop-sidebar").wait_for()

    try:
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-albums").click()
        page.get_by_test_id("audio-card-Private Record").click(position={"x": 12, "y": 12}, timeout=30_000)
        page.get_by_test_id("detail-play-btn").click()
        play_until(page, "prism-audio-element", 2)
        page.get_by_test_id("mini-player-toggle").click()
        page.wait_for_function("document.querySelector('[data-testid=prism-audio-element]').paused")
        heard = page.get_by_test_id("prism-audio-element").evaluate("audio => audio.currentTime")
        go(page, "settings", "general")
        page.get_by_test_id("settings-resume-on-launch").uncheck()
        switcher.click()
        expect(private_profile).to_be_visible()
        page.get_by_test_id("open-profile-btn").press("Enter")
        expect(profile_page).to_be_visible()
        expect(player).to_contain_text(tags["title"])
        assert page.evaluate("navigator.mediaSession.metadata?.title") == tags["title"]
        page.wait_for_function("""() => Object.keys(localStorage).some(key => {
            if (!key.startsWith('prism_launch_v1:')) return false;
            const state = JSON.parse(localStorage.getItem(key));
            return state.pages.at(-1)?.kind === 'me' && state.audio?.playing === false;
        })""", timeout=30_000)
        held = []
        for endpoint in ("profiles", "restrictions"):
            page.route(f"**/api/v1/me/{endpoint}", lambda route: held.append(route))
        requests = []
        page.on("request", lambda request: requests.append(request) if song["id"] in request.url else None)
        change_account("visitor", password)
        switcher.click()
        expect(page.get_by_test_id("profile-menu-header")).to_contain_text("Visitor")
        leaked = [view for view, element in (("menu", private_profile), ("page", profile_page), ("queue", player)) if element.count()]
        assert not leaked, f"previous login still visible: {leaked}"
        assert page.evaluate("navigator.mediaSession.metadata === null && navigator.mediaSession.playbackState === 'none'")
        assert not requests, "visitor requested the previous login's track"
        assert {urlparse(route.request.url).path for route in held} == {"/api/v1/me/profiles", "/api/v1/me/restrictions"}
        for route in held:
            route.continue_()
        page.unroute_all(behavior="wait")
        page.keyboard.press("Escape")
        go(page, "settings", "general")
        page.get_by_test_id("settings-resume-on-launch").check()
        change_account("admin", ADMIN_PASSWORD)
        expect(profile_page).to_be_visible()
        expect(player).to_contain_text(tags["title"])
        restored = reopened_at(page, "prism-audio-element")
        assert restored["paused"] and abs(restored["t"] - heard) < 1.5
        print(f"[ok] Private views: isolated menu, page, media controls and queue; listener resumed paused at {restored['t']:.2f}s")
    finally:
        browser_ctx.close()
    second = wait_until(lambda: listen_item(api, "track", "Second Tone"), 120, "second song")
    return profile["id"], song["id"], second["id"]


def private_search(ctx):
    api = ctx["api"]
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Young reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
    })
    browser_ctx, page, token = sign_in(ctx, "search-switch")
    switcher = page.get_by_test_id("profile-switcher-btn")
    field = page.get_by_test_id("global-search-input")
    results = page.get_by_test_id("global-search-results")
    pending, requests = [], []

    def hold(route):
        pending.append((route, route.fetch()))

    try:
        page.keyboard.press("Control+k")
        with page.expect_response("**/api/v1/search?*") as found:
            field.fill("Private Tone")
        song = next(item for item in found.value.json() if item["title"] == "Private Tone")
        assert song["progress"]["position_ms"] == 14_000
        expect(results).to_contain_text("Private Tone")
        expect(results).to_contain_text("Orchid Hall · Private Record")
        expect(results).not_to_contain_text("%")
        capture(page, page.get_by_test_id("global-search-dialog"), "private-search")
        wait_until(lambda: any(book["title"] == "Orchid Hall" for book in api("GET", "/api/v1/read/home")["all_books"]),
                   60, "the book named like the band")
        options = results.get_by_role("option")
        for typed in ("orc", "ORCHID HÁLL"):
            with page.expect_response("**/api/v1/search?*"):
                field.fill(typed)
            expect(options).to_have_count(4)
        order = options.evaluate_all("rows => rows.map(row => row.dataset.title)")
        assert order[:2] == ["Orchid Hall", "Private Record"] and sorted(order[2:]) == ["Private Tone", "Second Tone"], order
        expect(options.first).to_have_attribute("aria-selected", "true")
        expect(results.locator("[data-testid^=search-group-]").first).to_have_attribute("data-testid", "search-group-read")
        capture(page, page.get_by_test_id("global-search-dialog"), "artist-search")
        print("[ok] A band's name found its album and songs, below the book with exactly that title")
        field.fill("Private Tone")
        expect(options).to_have_count(1)
        began = time.monotonic()
        with page.expect_request("**/api/v1/playback/session") as play:
            page.get_by_test_id(f"search-play-{song['id']}").click()
        assert not play.value.post_data_json["start_position_ms"]
        heard = play_until(page, "prism-audio-element", .25)
        assert heard < 0.1 + time.monotonic() - began, heard
        page.get_by_test_id("mini-player-toggle").click()
        print(f"[ok] Song search retained artist and album. Play started at {heard:.2f}s with 14s stored")
        page.keyboard.press("Control+k")
        page.get_by_test_id("search-tab-listen").click()
        expect(results).to_contain_text("Private Tone")
        field.press("Escape")
        expect(field).not_to_be_visible()
        page.keyboard.press("Control+k")
        expect(field).to_have_value("Private Tone")
        expect(results).to_contain_text("Private Tone")
        page.route("**/api/v1/search?*", hold, times=1)
        with page.expect_request("**/api/v1/search?*"):
            field.fill("Second Tone")
        wait_until(lambda: page.wait_for_timeout(20) or pending, 5, "main search response", interval_s=0)
        route, response = pending[0]
        assert any(item["title"] == "Second Tone" for item in response.json())
        with page.expect_event("requestfailed", predicate=lambda req: req == route.request, timeout=30_000):
            field.press("Escape")
        expect(field).not_to_be_visible()
        page.on("request", lambda req: requests.append(req) if urlparse(req.url).path == "/api/v1/search" else None)
        switcher.click()
        page.get_by_test_id("profile-option-Young reader").press("Enter")
        expect(switcher).to_have_attribute("data-active-profile", "Young reader")
        assert api("GET", "/api/v1/me/restrictions", token=token)["profile_id"] == kids["id"]
        route.fulfill(response=response)
        page.keyboard.press("Control+k")
        expect(field).to_have_value("")
        expect(page.get_by_test_id("global-search-hint")).to_be_visible()
        assert not requests, "closed search repeated under the next profile"
        with page.expect_response("**/api/v1/search?*") as reply:
            field.fill("Second Tone")
        assert "tab=" not in reply.value.url and reply.value.json() == []
        with page.expect_response("**/api/v1/search?*") as reply:
            field.fill("orchid")
        assert reply.value.json() == [], "the band's name gave away hidden titles"
        expect(page.get_by_test_id("global-search-empty")).to_be_visible()
        expect(results.get_by_role("option")).to_have_count(0)
        print("[ok] Kids search starts blank, drops a delayed main reply and returns no unrated songs")
    finally:
        browser_ctx.close()


def interrupted_progress(ctx, profile_id, first, second):
    browser_ctx, page, token = sign_in(ctx, "progress-switch")
    api = ctx["api"]
    held = []

    def intercept(route):
        if not held:
            held.append(route)
        else:
            route.continue_()

    def position(item):
        summary = api("GET", f"/api/v1/items/{item}", token=token)["summary"]
        return (summary.get("progress") or {}).get("position_ms")

    def select(name, active):
        page.get_by_test_id("profile-switcher-btn").click()
        page.get_by_test_id(f"profile-option-{name}").press("Enter")
        expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", active)

    try:
        page.wait_for_function("() => localStorage.getItem('prism_progress_profile_v1') !== null")
        page.route("**/api/v1/progress/*", intercept)
        with page.expect_request(f"**/api/v1/progress/{first}"):
            page.evaluate("""([profile, first, second]) => {
                const {serverUrl, user} = JSON.parse(localStorage.getItem('prism_session_v1'));
                const entry = (key, itemId, position_ms, age) => ({
                    owner: `${serverUrl}|${user.id}|${key}`, itemId,
                    req: {position_ms, percent_complete: position_ms / 40000,
                          client_updated_at: new Date(Date.now() - age).toISOString()},
                });
                localStorage.setItem('prism_progress_queue_v1', JSON.stringify([
                    entry('main', first, 14000, 200), entry('main', second, 22000, 100),
                    entry(profile, second, 6000, 300),
                ]));
                window.dispatchEvent(new Event('online'));
            }""", [profile_id, first, second])
        select("Private profile", "Private profile")
        assert api("GET", "/api/v1/me/restrictions", token=token)["profile_id"] == profile_id
        page.wait_for_function("""() => {
            const queue = JSON.parse(localStorage.getItem('prism_progress_queue_v1') || '[]');
            return queue.length === 2 && queue.every(entry => entry.owner.endsWith('|main'));
        }""", timeout=30_000)
        assert position(second) == 6000
        with page.expect_response(f"**/api/v1/progress/{first}") as delayed:
            held[0].continue_()
        response = delayed.value
        assert response.status == 409, f"delayed main PUT: {response.status}, private position: {position(first)}"
        assert response.json()["code"] == "progress_owner_changed"
        assert position(first) is None and position(second) == 6000
        select("main", "main")
        page.wait_for_function("() => !localStorage.getItem('prism_progress_queue_v1')", timeout=30_000)
        assert position(first) == 14000 and position(second) == 22000
        print("[ok] Progress: delayed main PUT returned 409; private kept 6 s, main replayed 14 s and 22 s")
    finally:
        browser_ctx.close()


def delayed_car_link(ctx):
    api = ctx["api"]
    password = "car-fixture-pass"
    account = api("POST", "/api/v1/admin/users", {
        "username": "driver", "display_name": "Driver", "password": password, "is_admin": False,
    })
    browser_ctx, page, token = sign_in(ctx, "car-link", "driver", password)
    try:
        kids = api("POST", "/api/v1/me/profiles", {
            "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
            "max_bitrate_bps": None, "pin": None,
        }, token=token)
        page.add_init_script(MOBILE_COMMANDS + "\nwindow.failClear = true;")
        pending = []
        endpoint = "**/api/v1/auth/companion"

        def hold_first_link(route):
            if pending:
                route.continue_()
            else:
                pending.append((route, route.fetch()))

        page.route(endpoint, hold_first_link)
        with page.expect_request(endpoint):
            page.reload()
        page.get_by_test_id("profile-switcher-btn").click()
        wait_until(lambda: page.wait_for_timeout(20) or pending, 20, "held reply", interval_s=0)
        assert len(pending) == 1 and pending[0][1].status == 200
        page.wait_for_function("remoteCommands.size === 1")
        page.evaluate("window.previousCommand = remoteCommands.values().next().value; void 0")
        previous = pending[0][1].json()["access_token"]
        assert api("GET", "/api/v1/me/restrictions", token=previous)["profile_id"] is None
        restrictions = []
        page.route("**/api/v1/me/restrictions", lambda route: restrictions.append(route), times=1)
        with page.expect_request("**/api/v1/me/restrictions"):
            page.get_by_test_id("profile-option-Kids").press("Enter")
        page.wait_for_function("window.carLinks.length === 1", timeout=30_000)
        current = page.evaluate("window.car.accessToken")
        assert api("GET", "/api/v1/me/restrictions", token=current)["profile_id"] == kids["id"]
        restrictions[0].continue_()
        with page.expect_response("**/api/v1/auth/logout", timeout=30_000) as revoked:
            pending[0][0].fulfill(response=pending[0][1])
        assert revoked.value.status == 204
        assert revoked.value.request.header_value("authorization") == f"Bearer {previous}", "revoked a different session"
        assert page.evaluate("window.carLinks") == [f"{ctx['base']}|{account['id']}|{kids['id']}"], "old link replaced Kids"
        statuses = [api("GET", "/api/v1/auth/me", token=credential, raw=True)[0] for credential in (previous, current)]
        assert statuses == [401, 200], f"expected revoked main and active Kids, got {statuses}"
        page.evaluate("""previousCommand({action: 'playItems', items: [
            {id: 'old-track', title: 'Previous profile', itemKind: 'track'}]})""")
        assert page.evaluate("remoteCommands.size === 1 && ![...remoteCommands.values()].includes(previousCommand)"), \
            "previous profile still owns the remote commands"
        expect(page.get_by_test_id("mini-player")).to_have_count(0)
        page.get_by_test_id("profile-switcher-btn").click()
        page.get_by_test_id("sign-out-btn").click()
        page.get_by_test_id("auth-username").wait_for()
        page.wait_for_function("window.nativeCalls.includes('secureClear')")
        page.wait_for_function("remoteCommands.size === 0")
        calls = page.evaluate("window.nativeCalls")
        assert calls.count("clearCarSession") == 1 and "wipeOfflineVault" in calls and "clearProfilePins" in calls
        assert page.evaluate("window.car === null")
        print("[ok] Capacitor bridge double: retained Kids, revoked delayed main companion, cleaned up after audio failure")
    finally:
        browser_ctx.close()


def member_upload(ctx, root):
    api = ctx["api"]
    account = api("POST", "/api/v1/admin/users", {
        "username": "uploader", "display_name": "Uploader", "password": "upload-test-pass", "is_admin": False,
    })

    def source(name, mode="read_write"):
        folder = root / name
        folder.mkdir()
        return api("POST", "/api/v1/admin/sources", {
            "name": name, "driver_kind": "local_fs", "root_path_or_prefix": str(folder),
            "access_mode": mode, "watch_enabled": False,
        })["id"]

    def library(name, folders, default=None):
        return api("POST", "/api/v1/admin/libraries", {
            "name": name, "content_type": "mixed", "default_upload_source_id": default,
            "sources": [{"source_id": folder, "priority": index, "allow_uploads": folder != disabled,
                         "include_globs": [], "exclude_globs": []} for index, folder in enumerate(folders)],
        })["id"]

    disabled = source("Uploads off")
    archive = source("Archive", "read_only")
    alternate = source("Alternate")
    preferred = source("Preferred")
    inbox = source("Inbox")
    library("Private", [source("Secret")])
    shared = library("Shared", [source("Other")])
    movies = library("Movies", [disabled, archive, alternate, preferred], preferred)
    shows = library("Shows", [inbox, alternate])

    def grant(writable):
        api("PUT", f"/api/v1/admin/users/{account['id']}/permissions", {
            "permissions": [{"library_id": library_id, "access_level": "read_write" if library_id in writable else "read",
                             "can_delete": False, "can_download": False} for library_id in (shared, movies, shows)],
        })

    def refresh_permissions(writable):
        grant(writable)
        with page.expect_response("**/api/v1/uploads/targets", timeout=30_000):
            page.evaluate("document.dispatchEvent(new Event('visibilitychange', { bubbles: true }))")

    grant([movies, shows])
    browser_ctx, page, token = sign_in(ctx, "member", "uploader", "upload-test-pass")
    admin_calls = []
    page.on("request", lambda req: admin_calls.append(urlparse(req.url).path) if "/api/v1/admin/" in req.url else None)
    page.route("**/api/v1/uploads/targets", lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    go(page, "settings", "import")
    failure = page.get_by_test_id("import-destination-error")
    expect(failure).to_be_visible()
    expect(page.get_by_test_id("import-file-input")).to_be_disabled()
    expect(page.get_by_test_id("import-folder-input")).to_be_disabled()
    expect(page.get_by_test_id("import-all-tab").get_by_role("button", name="Add folder")).to_be_disabled()
    failure.get_by_role("button", name="Try again").click()
    lib = page.get_by_test_id("import-library-select")
    destination = page.get_by_test_id("import-source-select")
    expect(destination).to_have_value(preferred)
    assert not admin_calls, admin_calls
    assert lib.locator("option").evaluate_all("items => items.map(item => item.value)") == [movies, shows]
    assert set(destination.locator("option").evaluate_all("items => items.map(item => item.value)")) == {alternate, preferred}
    targets = api("GET", "/api/v1/uploads/targets", token=token)
    assert len(targets) == 4 and all(set(target) == {
        "library_id", "source_id", "name", "driver_kind", "encrypt_s3",
    } for target in targets), "upload picker must not expose paths, endpoints or credentials"
    destination.select_option(alternate)
    lib.select_option(shows)
    expect(destination).to_have_value(inbox)
    clip = root / "mystery_clip_01.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=160x90:d=1",
                    "-c:v", "libx264", str(clip)], check=True)
    page.get_by_test_id("import-file-input").set_input_files(clip)
    page.get_by_text("Upload anyway", exact=True).click(timeout=30_000)
    upload = page.get_by_test_id("start-import-upload-btn")
    expect(upload).to_be_enabled()
    capture(page, page.get_by_test_id("import-all-tab"), "upload")
    refresh_permissions([movies])
    expect(lib).to_have_value("")
    expect(upload).to_be_disabled()
    expect(page.get_by_test_id("import-folder-input")).to_be_disabled()
    expect(page.get_by_test_id(f"import-row-{clip.name}")).to_be_visible()
    refresh_permissions([movies, shows])
    expect(destination).to_have_value(inbox)
    expect(upload).to_be_enabled()
    with page.expect_request(lambda req: req.method == "POST" and urlparse(req.url).path == "/api/v1/uploads") as start:
        upload.click()
    creation = start.value.post_data_json
    assert (creation["target_library_id"], creation["target_source_id"]) == (shows, inbox)
    page.get_by_test_id(f"import-done-{clip.name}").wait_for(timeout=60_000)
    assert (root / "Inbox" / clip.name).read_bytes() == clip.read_bytes()
    assert {path.parent.name for path in root.glob(f"*/{clip.name}")} == {"Inbox"}
    row = page.get_by_test_id(f"import-row-{clip.name}")
    row.get_by_role("button", name="Remove").click()
    original = clip.read_bytes()
    chunk_size = 5 * 1024 * 1024
    replacement = original + (chunk_size + 8).to_bytes(4, "big") + b"free" + bytes(chunk_size)
    offsets = []
    page.on("request", lambda req: offsets.append(req.headers.get("upload-offset"))
            if req.method == "PATCH" and "/api/v1/uploads/" in req.url else None)
    clip.write_bytes(replacement)
    page.get_by_test_id("import-file-input").set_input_files(clip)
    page.get_by_text("Upload anyway", exact=True).click(timeout=30_000)
    completions = []

    def lose_first_reply(route):
        response = route.fetch()
        assert response.status == 201, response.status
        completions.append((route.request.url, route.request.post_data_json, response.json()))
        if len(completions) == 1:
            route.abort("connectionreset")
        else:
            route.fulfill(response=response)

    page.route("**/api/v1/uploads/*/complete", lose_first_reply)
    upload.click()
    page.get_by_test_id(f"import-done-{clip.name}").wait_for(timeout=60_000)
    assert len(completions) == 2 and completions[0] == completions[1], completions
    assert len(list((root / "Inbox").glob("*.mp4"))) == 2
    renamed = f"{clip.stem} (2){clip.suffix}"
    expect(row).to_contain_text(renamed)
    assert offsets == ["0", str(chunk_size)], offsets
    assert (root / "Inbox" / clip.name).read_bytes() == original
    assert (root / "Inbox" / renamed).read_bytes() == replacement
    page.unroute("**/api/v1/uploads/*/complete", lose_first_reply)
    row.get_by_role("button", name="Remove").click()
    offsets.clear()
    confirmed = []
    committed = []

    def interrupt_chunks(route):
        if route.request.method == "HEAD":
            response = route.fetch()
            assert response.status == 204, response.status
            confirmed.append(response.headers["upload-offset"])
            route.fulfill(response=response)
        elif route.request.method == "PATCH":
            offset = route.request.headers["upload-offset"]
            if offset == str(chunk_size) and offsets.count(offset) == 1:
                route.abort("connectionreset")
                return
            response = route.fetch()
            assert response.status == 204, response.status
            committed.append(offset)
            if offset == "0":
                route.abort("connectionreset")
            else:
                route.fulfill(response=response)
        else:
            route.continue_()

    page.route("**/api/v1/uploads/*", interrupt_chunks)
    interrupted = root / "mystery_clip_02.mp4"
    interrupted.write_bytes(replacement)
    page.get_by_test_id("import-file-input").set_input_files(interrupted)
    page.get_by_text("Upload anyway", exact=True).click(timeout=30_000)
    upload.click()
    page.get_by_test_id(f"import-done-{interrupted.name}").wait_for(timeout=60_000)
    assert offsets == ["0", str(chunk_size), str(chunk_size)], offsets
    assert confirmed == [str(chunk_size), str(chunk_size)], confirmed
    assert committed == ["0", str(chunk_size)], committed
    assert (root / "Inbox" / interrupted.name).read_bytes() == replacement
    page.unroute("**/api/v1/uploads/*", interrupt_chunks)
    offsets.clear()
    empty = root / "mystery_clip_03.srt"
    empty.touch()
    page.get_by_test_id("import-file-input").set_input_files(empty)
    page.get_by_text("Upload anyway", exact=True).click(timeout=30_000)
    upload.click()
    page.get_by_test_id(f"import-done-{empty.name}").wait_for(timeout=60_000)
    assert not offsets and (root / "Inbox" / empty.name).read_bytes() == b""
    batch = [root / f"mystery_clip_{index:02}.srt" for index in range(4, 8)]
    for subtitle in batch:
        subtitle.write_text(subtitle.name)
    page.get_by_test_id("import-file-input").set_input_files(batch)
    for subtitle in batch:
        page.get_by_test_id(f"import-row-{subtitle.name}").get_by_label("Upload anyway").check()
    held = []
    created = []

    def hold_first_two(route):
        created.append(route.request.post_data_json["relative_path"])
        if len(created) <= 2:
            held.append(route)
        else:
            route.continue_()

    page.route("**/api/v1/uploads", hold_first_two)
    upload.click()
    waiting = page.get_by_test_id(f"import-row-{batch[2].name}")
    expect(waiting).to_contain_text("Queued")
    waiting.get_by_role("button", name="Remove").click()
    expect(waiting).to_have_count(0)
    assert len(held) == len(created) == 2, created
    for route in held:
        route.continue_()
    for subtitle in [batch[0], batch[1], batch[3]]:
        page.get_by_test_id(f"import-done-{subtitle.name}").wait_for(timeout=60_000)
        assert (root / "Inbox" / subtitle.name).read_bytes() == subtitle.read_bytes()
    assert len(created) == 3 and batch[2].name not in created, created
    assert not (root / "Inbox" / batch[2].name).exists()
    page.unroute("**/api/v1/uploads", hold_first_two)

    attempts = []
    sessions = []
    page.on("request", lambda req: sessions.append(req.post_data_json["relative_path"])
            if req.method == "POST" and urlparse(req.url).path == "/api/v1/uploads" else None)

    def lose_offset(route):
        method = route.request.method
        if method not in ("PATCH", "HEAD"):
            route.continue_()
            return
        attempts.append((method, route.request.headers.get("upload-offset"), route.request.url))
        if len(attempts) == 1:
            assert route.fetch().status == 204
            route.abort("connectionreset")
        elif len(attempts) in (2, 3):
            route.fulfill(status=503 if len(attempts) == 2 else 403)
        else:
            route.continue_()

    def start_file(name):
        path = root / name
        path.write_bytes(replacement)
        page.get_by_test_id("import-file-input").set_input_files(path)
        entry = page.get_by_test_id(f"import-row-{name}")
        entry.get_by_label("Upload anyway").check()
        upload.click()
        return entry

    page.route("**/api/v1/uploads/*", lose_offset)
    retry_name = "mystery_clip_08.mp4"
    retry = start_file(retry_name)
    expect(retry).to_contain_text("403", timeout=15_000)
    expect(retry.get_by_role("button", name="Retry", exact=True)).to_be_visible()
    go(page, "settings", "general")
    go(page, "settings", "import")
    expect(destination).to_have_value(inbox)
    capture(page, retry, "upload-retry")
    retry.get_by_role("button", name="Retry", exact=True).press("Enter")
    expect(page.get_by_test_id(f"import-done-{retry_name}")).to_be_visible(timeout=60_000)
    page.unroute("**/api/v1/uploads/*", lose_offset)
    assert [(method, offset) for method, offset, _ in attempts] == [
        ("PATCH", "0"), ("HEAD", None), ("HEAD", None), ("HEAD", None), ("PATCH", str(chunk_size))], attempts
    assert len({url for _, _, url in attempts}) == 1 and sessions == [retry_name], sessions
    assert (root / "Inbox" / retry_name).read_bytes() == replacement

    online = []

    def lose_replies(route):
        response = route.fetch()
        assert response.status == 201, response.status
        completions.append((route.request.url, route.request.post_data_json, response.json()))
        if not online:
            route.abort("connectionreset")
        else:
            route.fulfill(response=response)

    offsets.clear()
    completions.clear()
    page.route("**/api/v1/uploads/*/complete", lose_replies)
    saved_name = "mystery_clip_10.mp4"
    saved = start_file(saved_name)
    expect(saved).to_contain_text("Waiting for connection", timeout=15_000)
    with page.expect_response(lambda res: res.request.method == "DELETE" and "/api/v1/uploads/" in res.url) as refused:
        saved.get_by_role("button", name="Cancel", exact=True).click()
    assert refused.value.status == 409
    expect(saved).to_contain_text("already be saved")
    online.append(True)
    saved.get_by_role("button", name="Retry", exact=True).click()
    expect(page.get_by_test_id(f"import-done-{saved_name}")).to_be_visible()
    assert len(completions) >= 3 and all(completion == completions[0] for completion in completions), completions
    assert offsets == ["0", str(chunk_size)] and sessions == [retry_name, saved_name], (offsets, sessions)
    assert (root / "Inbox" / saved_name).read_bytes() == replacement
    page.unroute("**/api/v1/uploads/*/complete", lose_replies)

    cancelled = []
    stalled = []

    def hold_tail(route):
        if route.request.method == "PATCH" and route.request.headers["upload-offset"] == str(chunk_size):
            stalled.append(route)
        elif route.request.method == "DELETE":
            cancelled.append(route.request.url)
            if len(cancelled) <= 2:
                route.fulfill(status=503 if len(cancelled) == 1 else 404)
            else:
                route.continue_()
        else:
            route.continue_()

    page.route("**/api/v1/uploads/*", hold_tail)
    cancel_name = "mystery_clip_09.mp4"
    with page.expect_request(lambda req: req.method == "PATCH" and req.headers.get("upload-offset") == str(chunk_size)):
        active = start_file(cancel_name)
    stage, = (root / "Inbox" / ".prism-tmp").iterdir()
    assert stage.read_bytes() == replacement[:chunk_size]
    refresh_permissions([])
    expect(page.get_by_test_id("import-no-destination")).to_be_visible()
    active.get_by_role("button", name="Cancel", exact=True).click()
    expect(active).to_contain_text("404", timeout=15_000)
    stalled[0].abort()
    assert stage.is_file()
    active.get_by_role("button", name="Retry cancellation").click()
    expect(active).to_have_count(0)
    assert cancelled == [stalled[0].request.url] * 3 and not stage.exists(), cancelled
    assert not (root / "Inbox" / cancel_name).exists() and sessions == [retry_name, saved_name, cancel_name], sessions
    page.unroute("**/api/v1/uploads/*", hold_tail)
    print("[ok] Import: 503 retried by itself, manual retry after a refusal, same session across navigation, revoked cancellation retry")
    grant([])
    go(page, "settings", "general")
    go(page, "settings", "import")
    expect(page.get_by_test_id("import-no-destination")).to_be_visible()
    expect(upload).to_be_disabled()
    assert not admin_calls, admin_calls
    api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": None, "pin": None,
    }, token=token)
    refresh_permissions([shows])
    expect(destination).to_have_value(inbox)
    stalled.clear()
    page.route("**/api/v1/uploads/*", hold_tail)
    with page.expect_request(lambda req: req.method == "PATCH" and req.headers.get("upload-offset") == str(chunk_size)):
        start_file("mystery_clip_11.mp4")
    restrictions = []
    page.route("**/api/v1/me/restrictions", lambda route: restrictions.append(route), times=1)
    page.get_by_test_id("profile-switcher-btn").click()
    with page.expect_event("requestfailed", predicate=lambda req: req.method == "PATCH", timeout=30_000) as stopped:
        page.get_by_test_id("profile-option-Kids").click()
    assert stopped.value.url == stalled[0].request.url
    stalled[0].abort()
    page.unroute("**/api/v1/uploads/*", hold_tail)
    page.locator('[data-testid="profile-switcher-btn"][data-active-profile="Kids"]').wait_for()
    restrictions[0].continue_()
    page.get_by_test_id("profile-switcher-btn").click()
    page.get_by_test_id("profile-option-main").click()
    page.get_by_test_id("profile-password-input").fill("upload-test-pass")
    page.get_by_test_id("profile-unlock-submit").click()
    page.locator('[data-testid="profile-switcher-btn"][data-active-profile="main"]').wait_for()
    go(page, "settings", "import")
    expect(destination).to_have_value(inbox)
    expect(page.locator('[data-testid^="import-row-"]')).to_have_count(0)
    api("DELETE", urlparse(stopped.value.url).path, token=token)
    assert not list((root / "Inbox" / ".prism-tmp").iterdir())
    page.get_by_test_id("import-file-input").set_input_files(clip)
    expect(row).to_be_visible()
    page.get_by_test_id("profile-switcher-btn").click()
    page.get_by_test_id("sign-out-btn").click()
    page.get_by_test_id("auth-username").fill("uploader")
    page.get_by_test_id("auth-password").fill("upload-test-pass")
    page.get_by_test_id("auth-submit").click()
    page.get_by_test_id("desktop-sidebar").wait_for()
    go(page, "settings", "import")
    expect(destination).to_have_value(inbox)
    expect(row).to_have_count(0)
    print("[ok] Import: profile switch aborts an in-flight chunk before restrictions reload; sign-out clears files")
    page.unroute_all(behavior="wait")
    browser_ctx.close()
    print("[ok] Member upload: targets, read-only reset, dropped chunks and confirmations, exact bytes, empty file")


def admin_upload_recovery(ctx, root):
    api = ctx["api"]
    folder = root / "Delivery"
    folder.mkdir()
    source = api("POST", "/api/v1/admin/sources", {
        "name": folder.name, "driver_kind": "local_fs", "root_path_or_prefix": str(folder),
        "access_mode": "read_write", "watch_enabled": False,
    })["id"]
    library = api("POST", "/api/v1/admin/libraries", {
        "name": "Transfers", "content_type": "mixed",
        "sources": [{"source_id": source, "priority": 0, "allow_uploads": True, "include_globs": [], "exclude_globs": []}],
    })["id"]
    account = api("POST", "/api/v1/admin/users", {
        "username": "courier", "display_name": "Courier", "password": "courier-test-pass", "is_admin": False,
    })["id"]
    user_path = f"/api/v1/admin/users/{account}"
    source_path = f"/api/v1/admin/sources/{source}"
    api("PUT", user_path + "/permissions", {
        "permissions": [{"library_id": library, "access_level": "read_write", "can_delete": False, "can_download": False}],
    })
    member = api("POST", "/api/v1/auth/login", {
        "username": "courier", "password": "courier-test-pass", "device_id": "desk", "device_name": "Desk", "platform": "web",
    })["access_token"]

    def begin(name, size=0):
        upload = api("POST", "/api/v1/uploads", {
            "target_library_id": library, "target_source_id": source, "relative_path": name, "plaintext_size_bytes": size,
        }, token=member)
        return f"/api/v1/uploads/{upload['upload_id']}"

    first = "recordings/" + "abandoned" * 12 + ".srt"
    pending = begin(first, 8)
    saved = begin("finished.srt", 4)
    last = begin("still-open.srt")
    browser_ctx, page, _ = sign_in(ctx, "recovery", touch=True)
    for path, data in [(pending, b"part"), (saved, b"done")]:
        written = browser_ctx.request.patch(ctx["base"] + path, data=data, headers={
            "Authorization": f"Bearer {member}", "Upload-Offset": "0",
        })
        assert written.status == 204, written.status
    stages = folder / ".prism-tmp"
    assert sorted(stage.read_bytes() for stage in stages.iterdir()) == [b"", b"done", b"part"]
    deletes = []
    page.on("request", lambda req: deletes.append(urlparse(req.url).path) if req.method == "DELETE" else None)
    go(page, "admin", "users")
    page.get_by_test_id("user-row-courier").click()
    page.get_by_test_id("user-delete").click()
    dialog = page.get_by_test_id("user-remove-dialog")
    with page.expect_response("**" + user_path) as rejected:
        page.get_by_test_id("user-remove-confirm").click()
    assert rejected.value.status == 409, rejected.value.status
    expect(dialog).to_contain_text(first)
    expect(dialog).to_contain_text("Delivery")
    expect(dialog).to_contain_text("disable the account")
    review = dialog.get_by_role("button", name="Cancel upload…")
    expect(review).to_be_focused()
    capture(page, dialog, "removal-blocked")
    page.keyboard.press("Enter")
    confirm = page.get_by_test_id("cancel-upload-dialog")
    expect(confirm).to_contain_text(first)
    expect(confirm).to_contain_text("start over")
    expect(confirm.get_by_role("button", name="Keep upload")).to_be_focused()
    page.keyboard.press("Enter")
    expect(review).to_be_focused()
    assert deletes == [user_path], deletes
    review.tap()
    cancel = confirm.get_by_role("button", name="Cancel upload", exact=True)
    page.route("**" + pending, lambda route: route.fulfill(status=503), times=1)
    cancel.tap()
    expect(confirm).to_contain_text("503")
    assert sorted(stage.read_bytes() for stage in stages.iterdir()) == [b"", b"done", b"part"]
    capture(page, confirm, "removal-retry")
    def lose_cancellation(route):
        assert route.fetch().status == 204
        route.abort("connectionreset")

    retry = confirm.get_by_role("button", name="Retry cancellation")
    page.route("**" + pending, lose_cancellation, times=1)
    retry.click()
    expect(confirm).to_contain_text("Connection lost")
    assert sorted(stage.read_bytes() for stage in stages.iterdir()) == [b"", b"done"]
    retry.click()
    expect(confirm).to_have_count(0)
    expect(dialog).to_have_count(0)
    assert deletes == [user_path, pending, pending, pending], deletes
    assert sorted(stage.read_bytes() for stage in stages.iterdir()) == [b"", b"done"]
    assert api("GET", user_path)["username"] == "courier"
    assert not (folder / first).exists()

    go(page, "admin", "libraries")
    page.get_by_test_id("library-card-Transfers").click()
    remove_source = page.get_by_test_id("source-remove-Delivery")
    remove_source.click()
    dialog = page.get_by_test_id("source-remove-dialog")
    remove = page.get_by_test_id("source-remove-confirm")
    remove.click()
    expect(dialog).to_contain_text("finished.srt")
    expect(dialog).to_contain_text("courier")
    dialog.get_by_role("button", name="Cancel upload…").click()
    api("POST", saved + "/complete", {}, token=member)
    cancel.click()
    expect(confirm).to_contain_text("already be saved")
    expect(cancel).to_have_count(0)
    confirm.get_by_role("button", name="Done", exact=True).click()
    assert (folder / "finished.srt").read_bytes() == b"done"
    assert deletes[-2:] == [source_path, saved], deletes
    remove_source.click()
    remove.click()
    expect(dialog).to_contain_text("still-open.srt")
    dialog.get_by_role("button", name="Cancel upload…").click()
    cancel.click()
    expect(confirm).to_have_count(0)
    expect(dialog).to_have_count(0)
    assert deletes[-2:] == [source_path, last], deletes
    assert not list(stages.iterdir())
    assert any(row["id"] == source for row in api("GET", "/api/v1/admin/sources"))
    remove_source.click()
    remove.click()
    expect(remove_source).to_have_count(0)
    assert not any(row["id"] == source for row in api("GET", "/api/v1/admin/sources"))
    assert (folder / "finished.srt").read_bytes() == b"done"
    go(page, "admin", "users")
    page.get_by_test_id("user-row-courier").click()
    page.get_by_test_id("user-delete").click()
    page.get_by_test_id("user-remove-confirm").click()
    page.get_by_test_id("user-row-admin").wait_for()
    assert api("GET", user_path, raw=True)[0] == 404
    assert deletes == [user_path, pending, pending, pending, source_path, saved, source_path, last, source_path, user_path], deletes
    page.unroute_all(behavior="wait")
    browser_ctx.close()
    print("[ok] Admin: confirmed upload cancellation, retry, concurrent publication and separate account/storage removal")


def transcode_settings(ctx):
    endpoint = "/api/v1/admin/settings/transcode"
    preferences = ["auto", "software", "prefer_videotoolbox", "prefer_nvenc", "prefer_qsv", "prefer_vaapi", "prefer_amf"]
    defaults = {"max_concurrent_transcodes": 2, "hls_segment_duration_secs": 4, "idle_timeout_minutes": 15,
                "temp_cache_max_mb": 4096, "max_output_mib": 0, "hw_accel_preference": "auto", "encoder_preferences": preferences}
    changed = {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 6, "idle_timeout_minutes": 30,
               "temp_cache_max_mb": 512, "max_output_mib": 8192, "hw_accel_preference": "software", "encoder_preferences": preferences}
    browser_ctx, page, token = sign_in(ctx, "encoder", touch=True)
    api = Api(ctx["base"], token)
    assert api("GET", endpoint) == defaults
    page.route(f"**{endpoint}", lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    go(page, "admin", "settings")
    row = page.get_by_test_id("transcode-row")
    row.get_by_role("button", name="Try again").click(timeout=30_000)
    expect(row).to_contain_text("2 slots · 4s segments · 15 min idle")
    edit = page.get_by_test_id("admin-edit-transcode")
    edit.press("Enter")
    dialog = page.get_by_test_id("transcode-dialog")
    limit = dialog.get_by_test_id("transcode-limit")
    seconds = dialog.get_by_test_id("transcode-seconds")
    idle = dialog.get_by_role("spinbutton", name="Idle timeout (minutes)")
    cache = dialog.get_by_role("spinbutton", name="Replay cache (MiB)")
    output = dialog.get_by_role("spinbutton", name="Output per conversion (MiB)")
    encoder = dialog.get_by_role("combobox", name="H.264 encoder")
    expect(limit).to_be_focused()
    expect(limit).to_have_value("2")
    expect(seconds).to_have_value("4")
    expect(idle).to_have_value("15")
    expect(cache).to_have_value("4096")
    expect(output).to_have_value("")
    expect(encoder).to_have_value("auto")
    assert encoder.locator("option").evaluate_all("options => options.map(option => option.value)") == preferences
    expect(dialog.get_by_text("Automatic tries hardware")).to_be_in_viewport(ratio=1)
    capture(page, dialog, "transcode")
    limit.fill("3")
    limit.press("Escape")
    expect(dialog).to_be_hidden()
    edit.click()
    expect(limit).to_have_value("2")
    for invalid in ("", "0", "33", "1.5"):
        limit.fill(invalid)
        limit.press("Enter")
        expect(dialog).to_be_visible()
        assert not limit.evaluate("input => input.validity.valid"), invalid
    assert api("GET", endpoint) == defaults
    limit.fill("1")
    limit.press("Tab")
    expect(seconds).to_be_focused()
    seconds.select_option("6")
    seconds.press("Tab")
    expect(idle).to_be_focused()
    for invalid in ("", "0", "121", "1.5"):
        idle.fill(invalid)
        idle.press("Enter")
        expect(dialog).to_be_visible()
        assert not idle.evaluate("input => input.validity.valid"), invalid
    idle.fill("30")
    idle.press("Tab")
    expect(cache).to_be_focused()
    for invalid in ("", "0", "1048577", "1.5"):
        cache.fill(invalid)
        cache.press("Enter")
        expect(dialog).to_be_visible()
        assert not cache.evaluate("input => input.validity.valid"), invalid
    cache.fill("512")
    cache.press("Tab")
    expect(output).to_be_focused()
    for invalid in ("-1", "0", "1048577", "1.5"):
        output.fill(invalid)
        output.press("Enter")
        expect(dialog).to_be_visible()
        assert not output.evaluate("input => input.validity.valid"), invalid
    output.fill("8192")
    output.press("Tab")
    expect(encoder).to_be_focused()
    encoder.select_option("software")
    page.route(f"**{endpoint}", lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    cache.press("Enter")
    expect(dialog.get_by_role("alert")).to_be_visible()
    expect(output).to_have_value("8192")
    expect(limit).to_have_value("1")
    expect(seconds).to_have_value("6")
    expect(idle).to_have_value("30")
    expect(cache).to_have_value("512")
    expect(encoder).to_have_value("software")
    assert api("GET", endpoint) == defaults
    dialog.get_by_role("button", name="Save").click()
    expect(dialog).to_be_hidden()
    assert api("GET", endpoint) == changed
    expect(row).to_contain_text("1 slot · 6s segments · 30 min idle")
    page.reload(wait_until="networkidle")
    go(page, "admin", "settings")
    expect(row).to_contain_text("1 slot · 6s segments · 30 min idle · 512 MiB cache · 8192 MiB per conversion · H.264: Software only")
    capture(page, row, "transcode-row")
    page.set_viewport_size({"width": 390, "height": 844})
    page.emulate_media(color_scheme="dark", reduced_motion="reduce")
    edit.tap()
    expect(output).to_have_value("8192")
    output.fill("")
    expect(limit).to_have_value("1")
    expect(seconds).to_have_value("6")
    expect(idle).to_have_value("30")
    expect(cache).to_have_value("512")
    expect(encoder).to_have_value("software")
    encoder.select_option("auto")
    cache.fill("1024")
    idle.fill("5")
    limit.fill("9")
    dialog.get_by_role("button", name="Cancel").tap()
    expect(dialog).to_be_hidden()
    assert api("GET", endpoint) == changed
    edit.tap()
    expect(output).to_have_value("8192")
    expect(encoder).to_have_value("software")
    dialog.get_by_role("button", name="Reset defaults").tap()
    expect(dialog).to_be_hidden()
    expect(row).to_contain_text("2 slots · 4s segments · 15 min idle · 4096 MiB cache · H.264: Automatic")
    assert api("GET", endpoint) == defaults
    page.set_viewport_size({"width": 1280, "height": 844})
    original = {"max_concurrent_transcodes": 2, "hls_segment_duration_secs": 4}
    with_idle = {**original, "idle_timeout_minutes": 15}
    with_cache = {**with_idle, "temp_cache_max_mb": 4096}
    for legacy in (original, with_idle, with_cache, {**with_cache, "hw_accel_preference": "software"}):
        page.route(f"**{endpoint}", lambda route: route.fulfill(json=legacy))
        page.reload(wait_until="networkidle")
        go(page, "admin", "settings")
        expect(row).not_to_contain_text("undefined")
        edit.click()
        if "hw_accel_preference" in legacy:
            expect(row).to_contain_text("H.264: Software only")
            expect(encoder).to_have_value("software")
            assert encoder.locator("option").evaluate_all("options => options.map(option => option.value)") == ["auto", "software"]
        else:
            expect(row).not_to_contain_text("H.264")
            expect(encoder).to_have_count(0)
        expect(cache).to_have_count(int("temp_cache_max_mb" in legacy))
        expect(output).to_have_count(0)
        expect(idle).to_have_count(int("idle_timeout_minutes" in legacy))
        limit.fill("3")
        with page.expect_request(lambda req: req.url.endswith(endpoint) and req.method == "PUT") as saved:
            limit.press("Enter")
        assert saved.value.post_data_json == {**legacy, "max_concurrent_transcodes": 3}
        expect(dialog).to_be_hidden()
        page.unroute(f"**{endpoint}")
    page.unroute_all(behavior="wait")
    browser_ctx.close()
    print("[ok] Transcoding: load and save retries, keyboard, validation, reload, touch cancel, reset and legacy workers")


SHOWS, BOOKS, SONGS = 430, 450, 1250
SHOW_CARDS = '[data-testid="shows-grid"] [data-testid^="media-card-"]'
# At 1400x900 allow ten six-column rows, including the rows buffered offscreen.
MAX_MOUNTED_SHOWS = 60


def fill_catalogue(ctx, root):
    """Shows, books and songs by the hundred, written straight into the worker's own database, and a member who
    sees only them. Titles count up from the newest. Every seventh show is rated R.
    """
    api = ctx["api"]
    media = root / "large"
    media.mkdir()
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Large", "driver_kind": "local_fs", "storage_connection_id": None, "encrypt_s3": False,
        "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media), "access_mode": "read_only", "watch_enabled": False,
    })["id"]
    library = api("POST", "/api/v1/admin/libraries", {
        "name": "Large", "content_type": "mixed", "description": None, "default_upload_source_id": None,
        "default_upload_subpath": None,
        "sources": [{"source_id": source, "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False}],
    })["id"]

    def items(kind, tab, count, title, rating="'PG'"):
        return f"""INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title,
                                            duration_ms, content_rating, added_at)
            SELECT gen_random_uuid(), '{library}', '{kind}', '{tab}', 'matched', name, name, 180000, {rating},
                   NOW() - make_interval(mins => n)
            FROM (SELECT n, '{title} ' || lpad(n::text, 4, '0') AS name FROM generate_series(1, {count}) n) numbered;"""

    pid, _, _, port, *_ = (root / "worker" / "pgdata" / "postmaster.pid").read_text().splitlines()
    postgres = Path(subprocess.run(["ps", "-ww", "-o", "command=", "-p", pid], check=True, capture_output=True, text=True).stdout.split(" -")[0])
    subprocess.run([str(postgres.with_name("psql")), "-qv", "ON_ERROR_STOP=1", f"postgres://prism@127.0.0.1:{port}/prism", "-c",
                    items("series", "watch", SHOWS, "Harbor", "CASE WHEN n % 7 = 0 THEN 'R' ELSE 'PG' END")
                    + items("ebook", "read", BOOKS, "Tome")
                    + items("track", "listen", SONGS, "Tune")
                    + f"INSERT INTO ebook_details (item_id, format) SELECT id, 'epub' FROM media_items WHERE library_id = '{library}' AND item_kind = 'ebook';"
                    + "ANALYZE;"], check=True)
    member = api("POST", "/api/v1/admin/users", {
        "username": "collector", "display_name": "Collector", "password": "collector-pass", "is_admin": False,
    })
    api("PUT", f"/api/v1/admin/users/{member['id']}/permissions", {"permissions": [
        {"library_id": library, "access_level": "read", "can_delete": False, "can_download": False}]})


def scroll_to_last(page, cards, last, total):
    """Scrolls like a reader, a screen at a time, until the last title shows. Every title came once."""
    target = page.get_by_test_id(last)
    page.wait_for_function("""([cards, last]) => {
        const end = document.querySelector(`[data-testid="${last}"]`);
        if (end) { end.scrollIntoView({ block: 'center' }); return true; }
        window.scrollBy(0, window.innerHeight);
        return false;
    }""", arg=[cards, last], polling=50, timeout=90_000)
    expect(target).to_be_in_viewport()
    ids = page.locator(cards).evaluate_all("cards => cards.map(card => card.dataset.testid)")
    assert len(ids) == len(set(ids)) == total, (len(ids), len(set(ids)), total)
    assert page.get_by_test_id("more-pages").count() == 0


def scroll_shows(page, numbers):
    """Check every mounted window and count each position once as it enters the viewport."""
    expected = [f"media-card-Harbor {n:04}" for n in numbers]
    posters = page.locator(SHOW_CARDS)
    posters.first.wait_for()
    seen = peak = 0
    deadline = time.monotonic() + 90
    while seen < len(expected):
        assert time.monotonic() < deadline, f"Shows stalled after {seen} of {len(expected)}"
        cards = posters.evaluate_all("""cards => cards.map(card => {
            const item = card.closest('[role="listitem"]');
            const rect = card.getBoundingClientRect();
            return [Number(item?.getAttribute('aria-posinset')), card.dataset.testid,
                    Number(item?.getAttribute('aria-setsize')), rect.bottom > 0 && rect.top < innerHeight];
        })""")
        assert 0 < len(cards) <= MAX_MOUNTED_SHOWS, f"Shows mounted {len(cards)} cards after {seen} titles"
        peak = max(peak, len(cards))
        first = cards[0][0]
        for index, (pos, title, size, visible) in enumerate(cards):
            assert pos == first + index and 1 <= pos <= size <= len(expected), (title, first, index, pos, size)
            assert title == expected[pos - 1], (pos, title, expected[pos - 1])
            if visible and pos > seen:
                assert pos == seen + 1, f"Shows skipped from {seen} to {pos}"
                seen = pos
        if seen < len(expected):
            page.evaluate("""() => {
                window.scrollBy(0, innerHeight * 0.75);
                return new Promise(requestAnimationFrame);
            }""")

    assert first > 1, "The first row was never recycled"
    expect(page.get_by_test_id("more-pages")).to_have_count(0)
    last = page.get_by_test_id("shows-grid").get_by_test_id(expected[-1])
    last.scroll_into_view_if_needed()
    expect(last).to_be_in_viewport(ratio=1)
    print(f"[ok] Shows reached all {seen} titles in order with at most {peak} cards mounted")
    return last


def whole_library(ctx, root):
    """A large library's Shows, Read and Songs scroll to their last title, and a detail page returns to the same spot."""
    fill_catalogue(ctx, root)
    browser, page, token = sign_in(ctx, "whole-library", "collector", "collector-pass")
    try:
        Api(ctx["base"], token)("POST", "/api/v1/me/profiles", {
            "name": "Junior", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
        })
        page.emulate_media(reduced_motion="reduce")
        go(page, "watch", "shows")
        show = scroll_shows(page, range(1, SHOWS + 1))
        # Stay just above the end so a jump to the bottom can't pass for restoration.
        page.evaluate("window.scrollBy(0, -13)")
        position = "card => [window.scrollY, card.getBoundingClientRect().top]"
        place, top = show.evaluate(position)
        assert place > 5000, place
        show.click(position={"x": 12, "y": 12})
        expect(page.get_by_test_id("detail-title")).to_have_text(f"Harbor {SHOWS:04}")
        page.get_by_test_id("detail-back").click()
        expect(show).to_be_in_viewport()
        page.wait_for_function("y => window.scrollY === y", arg=place, timeout=10_000)
        restored = show.evaluate(position)
        assert restored == [place, top], (restored, [place, top])
        mounted = page.locator(SHOW_CARDS).count()
        assert 0 < mounted <= MAX_MOUNTED_SHOWS, f"Back mounted {mounted} cards"
        print(f"[ok] Back restored the last show at scroll Y {place} and card top {top}")
        capture(page, show, "shows-last", at_end=True)

        go(page, "read", "library")
        expect(page.get_by_test_id("read-filter-all")).to_have_text(f"All {BOOKS}")
        scroll_to_last(page, '[data-testid="books-grid"] [data-testid^="book-card-"]', f"book-card-Tome {BOOKS:04}", BOOKS)
        print(f"[ok] Read scrolled to the last of {BOOKS} books")

        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        with page.expect_response(lambda r: "/listen/items?kind=track" in r.url) as rest:
            page.get_by_test_id("play-all-tracks-btn").click()
        assert rest.value.ok
        expect(page.get_by_test_id("listen-sub-queue")).to_contain_text(str(min(SONGS, 1200)), timeout=60_000)
        page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
        scroll_to_last(page, '[data-testid^="track-row-"]', f"track-row-Tune {SONGS:04}", SONGS)
        print(f"[ok] Songs scrolled to the last of {SONGS}; Play all queued past the first page")

        # TV mode by remote: Down reaches the last show, and Back from its page returns to its card.
        page.goto(f"{ctx['base']}/?tv=1")
        page.get_by_test_id("tv-nav-shows").click()
        page.get_by_test_id("tv-shows-grid").wait_for()
        page.wait_for_function("""last => {
            const end = document.querySelector(`[data-testid="${last}"]`);
            if (document.activeElement === end) return true;
            if (end) end.focus();
            else document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
            return false;
        }""", arg=f"tv-card-Harbor {SHOWS:04}", polling=30, timeout=90_000)
        page.keyboard.press("Enter")
        expect(page.get_by_test_id("tv-detail-title")).to_have_text(f"Harbor {SHOWS:04}")
        page.keyboard.press("Escape")
        expect(page.get_by_test_id(f"tv-card-Harbor {SHOWS:04}")).to_be_focused()
        expect(page.get_by_test_id(f"tv-card-Harbor {SHOWS:04}")).to_be_in_viewport()
        print(f"[ok] TV mode reached the last of {SHOWS} shows by remote and Back returned to its card")

        # A child's list ends sooner: the R shows are neither listed nor counted.
        page.goto(ctx["base"])
        page.get_by_test_id("profile-switcher-btn").click()
        page.get_by_test_id("profile-option-Junior").click()
        expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Junior")
        go(page, "watch", "shows")
        allowed = [n for n in range(1, SHOWS + 1) if n % 7]
        scroll_shows(page, allowed)
        print(f"[ok] A child's profile reached the last of its {len(allowed)} shows and saw none rated R")
    finally:
        browser.close()


def main():
    env = {key: value for key, value in os.environ.items() if key != "DATABASE_URL" and not key.startswith("PRISM_")}
    for provider in ("TMDB", "TVMAZE", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE", "LRCLIB", "DEEZER", "ITUNES"):
        env[f"PRISM_{provider}_API_BASE_URL"] = "http://127.0.0.1:9"
    with tempfile.TemporaryDirectory(prefix="prism-p7-web-") as temp:
        root = Path(temp)
        proc, log, base = start_worker(env, root / "worker", root / "worker.log")
        try:
            api = Api(base)
            api.token = api("POST", "/api/v1/auth/bootstrap", {
                "username": "admin", "display_name": "Admin", "password": ADMIN_PASSWORD,
            })["access_token"]
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(headless=True, args=["--disable-audio-output"])
                ctx = {"api": api, "base": base, "browser": browser, "page_errors": []}
                progress_fixture = private_views(ctx, root)
                interrupted_progress(ctx, *progress_fixture)
                private_search(ctx)
                delayed_refresh(ctx)
                delayed_car_link(ctx)
                member_upload(ctx, root)
                admin_upload_recovery(ctx, root)
                transcode_settings(ctx)
                whole_library(ctx, root)
                assert not ctx["page_errors"], ctx["page_errors"]
                browser.close()
        finally:
            stop_worker(proc, log)
        assert proc.returncode == 0, f"worker did not shut down cleanly: {proc.returncode}"


if __name__ == "__main__":
    main()
