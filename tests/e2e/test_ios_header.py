"""Run after building @prism/web. Checks the page WebKit extends during bounce, without UIKit."""

from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

from player_ui import MOBILE_COMMANDS

DIST = Path(__file__).resolve().parents[2] / "apps/web/dist"


def serve(route):
    path = urlsplit(route.request.url).path
    if path == "/" or path.startswith("/assets/"):
        return route.fulfill(path=DIST / (path.lstrip("/") or "index.html"))
    if path == "/api/v1/watch/home":
        movie = dict(id="sunset", item_kind="movie", title="Sunset", year=2020,
                     backdrop_artifact_id="amber", overview="A long story. " * 150)
        return route.fulfill(json=dict(recent_movies=[movie], continue_watching=[], up_next=[]))
    if path == "/api/v1/artifacts/amber":
        return route.fulfill(content_type="image/svg+xml", body="""
            <svg xmlns="http://www.w3.org/2000/svg" width="1440" height="810">
                <rect width="100%" height="100%" fill="#db940f"/>
            </svg>""")
    if path == "/api/v1/me/restrictions":
        return route.fulfill(json={"active_profile_id": None})
    if path == "/api/v1/me/profiles":
        return route.fulfill(json={"profiles": [], "active_profile_id": None})
    if path == "/api/v1/libraries":
        return route.fulfill(json=[])
    return route.fulfill(status=404, json={})


def canvas(page):
    root, body = page.evaluate("""() => [document.documentElement, document.body]
        .map(node => getComputedStyle(node).backgroundColor)""")
    assert root == body and root != "rgba(0, 0, 0, 0)", (root, body)
    return root


def check(browser):
    page = browser.new_page(viewport={"width": 390, "height": 844}, reduced_motion="reduce", color_scheme="dark")
    page.route("**/*", serve)
    page.add_init_script(MOBILE_COMMANDS + """
        window.CapacitorCustomPlatform.name = 'ios';
        window.WebSocket = class { addEventListener() {} close() {} };
        localStorage.setItem('prism_session_v1', JSON.stringify({
            serverUrl: location.origin, accessToken: 'fixture', workerId: 'offline',
            user: {id: 'viewer', username: 'viewer', display_name: 'Viewer'}
        }));
    """)
    page.goto("https://prism.invalid")
    card = page.get_by_test_id("media-card-Sunset").first
    card.wait_for()
    home = canvas(page)
    accent = page.evaluate("getComputedStyle(document.documentElement).getPropertyValue('--accent')")
    card.click(position={"x": 12, "y": 12})
    movie = page.get_by_test_id("movie-page")
    movie.wait_for()
    page.wait_for_function("old => getComputedStyle(document.documentElement).getPropertyValue('--accent') !== old",
                           arg=accent)
    detail = canvas(page)
    assert detail != home

    back = page.get_by_test_id("detail-back")
    assert back.evaluate("b => getComputedStyle(b.closest('header')).position") == "fixed"
    for inset in (47, 62):
        page.evaluate("n => document.documentElement.style.setProperty('--app-inset-top', n + 'px')", inset)
        assert back.bounding_box()["y"] >= inset
        assert movie.bounding_box()["y"] == 0
    page.get_by_test_id("detail-overview").click()
    page.evaluate("scrollTo(0, document.documentElement.scrollHeight)")
    page.wait_for_function("scrollY > 0")
    assert canvas(page) == detail
    page.emulate_media(color_scheme="light")
    page.wait_for_function("document.documentElement.dataset.theme === 'light'")
    light_detail = canvas(page)
    assert light_detail != detail
    back.click()
    card.wait_for()
    assert canvas(page) not in (home, light_detail)
    page.close()


if __name__ == "__main__":
    with sync_playwright() as playwright:
        with playwright.webkit.launch() as browser:
            check(browser)
            print("WebKit passed the iOS header, detail canvas, theme change and Back checks")
