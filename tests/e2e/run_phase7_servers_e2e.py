"""One app signed in to two servers: adding, switching, two tabs, a kids profile and signing out."""

import os
import tempfile
from pathlib import Path

from run_phase6_web_e2e import ADMIN_PASSWORD, Api, audio, go, listen_item, sign_in, start_worker, stop_worker, wait_until
from run_phase7_audio_e2e import add_library, run_media_test

HOME, CABIN = "Phase 7 E2E", "Cabin"
SONGS = {HOME: "Lantern Street", CABIN: "Pine Road"}
SHOTS = os.environ.get("PRISM_P7_SHOTS")


def library(name):
    def create(media):
        audio(media / "Music" / "Two Towns" / "Homes" / f"01 {SONGS[name]}.mp3", 5, 330,
              tags={"title": SONGS[name], "artist": "Two Towns", "album": "Homes", "track": "1"})
    return create


def prepare(api, name=HOME):
    wait_until(lambda: listen_item(api, "track", SONGS[name]), 90, SONGS[name])


def on(page, name):
    """This tab shows the songs of `name` and nothing of the other server."""
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    page.get_by_test_id(f"track-row-{SONGS[name]}").wait_for(timeout=30_000)
    other = CABIN if name == HOME else HOME
    assert not page.get_by_test_id(f"track-row-{SONGS[other]}").count()


def menu(page):
    page.get_by_test_id("profile-switcher-btn").click()
    page.get_by_test_id("sign-out-btn").wait_for()
    return page.get_by_test_id("switch-server")


def sign_in_here(page, address=None, username="admin", password=ADMIN_PASSWORD):
    if address:
        page.get_by_test_id("worker-url-input").fill(address)
        page.get_by_test_id("worker-url-input").press("Enter")
    page.get_by_test_id("auth-username").fill(username)
    page.get_by_test_id("auth-password").fill(password)
    page.locator("[data-testid=auth-submit]:enabled").click()
    page.get_by_test_id("desktop-sidebar").wait_for(state="attached", timeout=60_000)


def shot(page, name):
    if not SHOTS:
        return
    size = page.viewport_size
    for theme in ("dark", "light"):
        page.emulate_media(color_scheme=theme)
        page.wait_for_timeout(500)
        page.screenshot(path=Path(SHOTS) / f"servers-{name}-{size['width']}-{theme}.png")
    page.emulate_media(color_scheme="dark")


def protected_profile(page):
    pin = page.get_by_test_id("profile-pin-input")
    password = page.get_by_test_id("profile-password-input")
    submit = page.get_by_test_id("profile-unlock-submit")
    error = page.get_by_test_id("profile-switch-error")
    kids = page.locator("[data-testid=profile-switcher-btn][data-active-profile=Kids]")
    menu(page)
    page.get_by_test_id("profile-option-Kids").click()
    pin.fill("0000")
    submit.click()
    error.wait_for()
    page.get_by_role("button", name="Use account password").click()
    assert password.input_value() == "" and not error.count()
    password.fill("unsubmitted")
    page.get_by_role("button", name="Use profile PIN").click()
    assert pin.input_value() == ""
    pin.fill("4831")
    submit.click()
    kids.wait_for(timeout=30_000)

    menu(page)
    page.get_by_test_id("profile-option-main").click()
    password.fill(ADMIN_PASSWORD)
    assert not page.get_by_role("button", name="Use profile PIN").count()
    submit.click()
    page.locator("[data-testid=profile-switcher-btn][data-active-profile=main]").wait_for(timeout=30_000)
    menu(page)
    page.get_by_test_id("profile-option-Kids").click()
    page.get_by_role("button", name="Use account password").click()
    password.fill(ADMIN_PASSWORD)
    submit.click()
    kids.wait_for(timeout=30_000)
    print("[ok] The worker accepted the profile PIN and the account password separately. Changing methods cleared the input")


def servers(ctx, cabin):
    context, page, _ = sign_in(ctx, "servers")
    logins = []
    context.on("request", lambda request: logins.append(request.url) if request.url.endswith("/auth/login") else None)
    on(page, HOME)
    second = context.new_page()
    second.goto(ctx["base"], wait_until="networkidle")

    # Another server, typed without http://. The first login stays.
    assert not menu(page).count()
    page.get_by_test_id("add-server").click()
    page.get_by_test_id("other-server").get_by_text(HOME, exact=True).wait_for()
    assert page.get_by_test_id("worker-url-input").input_value() == ""
    assert page.get_by_test_id("auth-submit").is_disabled()
    shot(page, "add")
    page.set_viewport_size({"width": 390, "height": 844})
    shot(page, "add")
    page.set_viewport_size({"width": 1400, "height": 900})
    sign_in_here(page, cabin.removeprefix("http://"))
    on(page, CABIN)
    # The second tab is on the new server without being touched.
    on(second, CABIN)
    print("[ok] A second server was added and both tabs show its library")

    # Browser engines put different whitespace between the server and account labels.
    saved = menu(page)
    saved.get_by_text(HOME, exact=True).wait_for()
    saved.get_by_text("Admin", exact=True).wait_for()
    assert saved.count() == 1, saved.all_inner_texts()
    shot(page, "menu")
    page.set_viewport_size({"width": 390, "height": 844})
    page.keyboard.press("Escape")
    menu(page)
    shot(page, "menu")
    page.keyboard.press("Escape")
    page.set_viewport_size({"width": 1400, "height": 900})
    menu(page).click()
    page.wait_for_function("url => JSON.parse(localStorage.prism_session_v1).serverUrl === url", arg=ctx["base"])
    on(page, HOME)
    on(second, HOME)
    page.reload(wait_until="networkidle")
    on(page, HOME)
    assert len(logins) == 1, logins
    print("[ok] Switching back needed no password, in either tab or after a reload")
    second.close()

    # A child can't reach the other login, from the menu or by signing out.
    ctx["api"]("POST", "/api/v1/admin/users", {
        "username": "guest", "display_name": "Guest", "password": "guest-fixture-pass", "is_admin": False,
    })
    ctx["api"]("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": None, "pin": "4831",
    })
    page.reload(wait_until="networkidle")
    protected_profile(page)
    assert not menu(page).count() and not page.get_by_test_id("add-server").count()
    page.get_by_test_id("sign-out-btn").click()
    page.get_by_test_id("auth-screen").wait_for()
    page.wait_for_timeout(500)
    assert not page.get_by_test_id("other-server").count()
    print("[ok] A kids profile was offered no other login")

    sign_in_here(page, username="guest", password="guest-fixture-pass")
    page.reload(wait_until="networkidle")
    other_logins = menu(page)
    page.get_by_test_id("add-server").wait_for()
    assert not other_logins.count()
    page.get_by_test_id("sign-out-btn").click()
    page.get_by_test_id("auth-screen").wait_for()
    assert not page.get_by_test_id("other-server").count()
    print("[ok] Signing in as a different member kept the previous account's other login private")

    # The same account can resume its saved logins.
    sign_in_here(page)
    menu(page).click()
    on(page, CABIN)
    menu(page)
    page.get_by_test_id("sign-out-btn").click()
    page.get_by_test_id("other-server").click()
    on(page, HOME)
    assert not menu(page).count()
    assert len(logins) == 3, logins
    print("[ok] Signing out of one server left the other signed in")
    context.close()


def exercise(ctx, _items):
    env = {key: value for key, value in os.environ.items() if key != "DATABASE_URL" and not key.startswith("PRISM_")}
    env |= {f"PRISM_{service}_API_BASE_URL": "http://127.0.0.1:9" for service in
            ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE", "LRCLIB", "DEEZER", "ITUNES", "TVMAZE")}
    with tempfile.TemporaryDirectory(prefix="prism-p7-cabin-", dir=os.environ.get("PRISM_TEST_DATA_DIR")) as tmp:
        root = Path(tmp)
        library(CABIN)(root / "media")
        worker, log, base = start_worker(env, root / "worker", root / "worker.log")
        try:
            api = Api(base)
            add_library(api, root / "media", name=CABIN)
            prepare(api, CABIN)
            servers(ctx, base)
        finally:
            stop_worker(worker, log)


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(library(HOME), prepare, exercise, webkit=webkit)
