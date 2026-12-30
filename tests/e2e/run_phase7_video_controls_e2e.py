"""One HTML5 transport across phone rotation, missing previews and worker conversion."""

import os
import re
import sys
from pathlib import Path

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import mouse_drag, touch_drag, touch_tap
from run_phase7_audio_e2e import FILM, VIDEO, make_subtitled_movie, prepare, run_media_test, sign_in, wait_until

SCRUB = "trickplay-scrub"
SESSION = "**/api/v1/playback/session"


def prepare_movie(api):
    item = prepare(api)
    wait_until(lambda: api("GET", f"/api/v1/items/{item}").get("trickplay_vtt_artifact_id"), 120, "trickplay")
    return item


def check_layout(modal):
    # Include the header actions. The close button can be clipped even if the sheet hides overflow.
    issues = modal.evaluate("""modal => {
        const issues = [];
        if (modal.scrollWidth > modal.clientWidth + 1 || document.documentElement.scrollWidth > innerWidth + 1)
            issues.push('horizontal overflow');
        const nodes = modal.querySelectorAll('button, select, input, [role=slider], video, ' +
            '[data-testid=video-elapsed], [data-testid=video-duration]');
        for (const node of nodes) {
            if (!node.getClientRects().length) continue;
            const {left, right, top, bottom, width, height} = node.getBoundingClientRect();
            const label = node.getAttribute('aria-label') || node.dataset.testid || node.textContent;
            if (!width || !height || left < -1 || right > innerWidth + 1 || top < -1 || bottom > innerHeight + 1)
                issues.push([label, left, top, right, bottom]);
            if (node.matches('button, select, input, [role=slider]') &&
                !node.contains(document.elementFromPoint(left + width / 2, top + height / 2)))
                issues.push([label, 'obstructed']);
        }
        return issues;
    }""")
    assert not issues, (modal.page.viewport_size, issues)


def check_transport(modal):
    video = modal.get_by_test_id(VIDEO)
    timeline = modal.get_by_test_id(SCRUB)
    expect(modal.locator("video")).to_have_count(1)
    expect(timeline).to_be_visible()
    assert not video.evaluate("v => v.controls"), (
        "HTMLVideoElement.controls is enabled alongside the visible Prism timeline"
    )
    expect(modal.get_by_text(FILM, exact=True)).to_be_visible()
    expect(modal.get_by_role("button", name=re.compile("^(Play|Pause)$"))).to_have_count(1)
    # Count all non-volume sliders so a duplicate with a different name or test id still fails.
    expect(modal.get_by_role("slider", name=re.compile("^(?!Volume$)", re.I))).to_have_count(1)
    expect(timeline).to_have_accessible_name(re.compile("seek|timeline|position", re.I))
    expect(timeline).to_have_attribute("aria-valuemax", "24")
    expect(modal.get_by_test_id("close-player-btn")).to_have_accessible_name("Close player")
    expect(modal.get_by_test_id("video-elapsed")).to_be_visible()
    expect(modal.get_by_test_id("video-duration")).to_be_visible()
    expect(modal.get_by_test_id("video-duration")).to_have_text("0:24")
    check_layout(modal)


def check_landing(modal, seconds):
    video = modal.get_by_test_id(VIDEO)
    modal.page.wait_for_function("""([v, target]) => v.paused && !v.seeking && v.readyState >= 2 &&
        Math.abs(v.currentTime - target) < 0.25""", arg=[video.element_handle(), seconds], timeout=15_000)
    clock = f"0:{int(seconds):02d}"
    expect(modal.get_by_test_id("video-elapsed")).to_have_text(clock)
    expect(modal.get_by_test_id(SCRUB)).to_have_attribute("aria-valuetext", f"{clock} of 0:24")


def capture(modal, name):
    if shots := os.environ.get("PRISM_P7_SHOTS"):
        modal.page.screenshot(path=Path(shots) / f"video-{name}.png", animations="disabled")


def reveal_over_pause(modal, pause):
    """A tap where Pause used to be should only bring the controls back."""
    page = modal.page
    button = pause.element_handle()
    box = pause.bounding_box()
    x, y = box["x"] + box["width"] / 2, box["y"] + box["height"] / 2
    page.touchscreen.tap(x, y / 2)
    page.wait_for_function("([button, x, y]) => !button.contains(document.elementFromPoint(x, y))",
                           arg=[button, x, y])
    page.touchscreen.tap(x, y)
    assert not modal.get_by_test_id(VIDEO).evaluate("v => v.paused"), "reveal tap also paused playback"


def without_previews(route):
    response = route.fetch()
    detail = response.json()
    detail.update(trickplay_vtt_artifact_id=None, trickplay_sprite_artifact_id=None)
    route.fulfill(response=response, json=detail)


def exercise(ctx, item):
    # New clients avoid carrying trickplay data in the query cache between runs.
    for previews in (True, False):
        context, page, _ = sign_in(ctx, f"controls-{previews}", touch=True)
        try:
            if not previews:
                page.route(f"**/api/v1/items/{item}", without_previews)

            page.set_viewport_size({"width": 390, "height": 844})
            page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
            with page.expect_response(SESSION) as opened:
                page.get_by_test_id("detail-play-btn").click()
            assert opened.value.json()["delivery"] == "worker_stream"
            modal = page.get_by_test_id("video-player-modal")
            video = modal.get_by_test_id(VIDEO)
            page.wait_for_function("v => v.readyState >= 2 && v.videoWidth && !v.paused", arg=video.element_handle())
            expect(modal.get_by_test_id(SCRUB)).to_be_visible()
            capture(modal, f"portrait-{previews}")
            check_transport(modal)
            pause = modal.get_by_role("button", name="Pause", exact=True)
            play = modal.get_by_role("button", name="Play", exact=True)
            reveal_over_pause(modal, pause)
            pause.tap()
            expect(video).to_have_js_property("paused", True)
            play.tap()
            start = video.evaluate("v => v.currentTime")
            page.wait_for_function("([v, start]) => !v.paused && v.currentTime > start + 0.25",
                                   arg=[video.element_handle(), start])
            pause.tap()
            expect(video).to_have_js_property("paused", True)

            cdp = context.new_cdp_session(page)
            # Fractions of the 24 s fixture land well inside a clock second despite pixel rounding.
            touch_tap(cdp, page, SCRUB, 0.31)
            check_landing(modal, 7.44)
            page.set_viewport_size({"width": 844, "height": 390})
            capture(modal, f"landscape-{previews}")
            check_transport(modal)

            def during_drag():
                expect(modal.get_by_test_id("trickplay-preview")).to_have_count(int(previews))
                expect(modal.get_by_test_id("video-elapsed")).to_have_text("0:16")
                assert abs(video.evaluate("v => v.currentTime") - 7.44) < 0.25, "sought before release"

            touch_drag(page, cdp, SCRUB, 0.31, 0.69, during_drag)
            check_landing(modal, 16.56)
            page.set_viewport_size({"width": 1280, "height": 844})
            capture(modal, f"desktop-{previews}")
            check_transport(modal)
            mouse_drag(page, SCRUB, 0.69, 0.31)
            check_landing(modal, 7.44)
            # The player and the focused slider must not both handle the same arrow key.
            modal.get_by_test_id(SCRUB).press("ArrowRight")
            check_landing(modal, 12.44)
            print(f"[ok] Direct playback, previews={previews}, touch, mouse and keyboard seeks, clock and bounds")

            if not previews:
                with page.expect_response(SESSION) as converted:
                    modal.get_by_role("combobox", name="Audio track").select_option("2")
                assert converted.value.json()["delivery"] == "worker_hls"
                check_landing(modal, 12.44)
                check_transport(modal)
                mouse_drag(page, SCRUB, 0.52, 0.69)
                check_landing(modal, 16.56)
                print("[ok] Converted playback without previews retained a single 24-second timeline")
            page.set_viewport_size({"width": 390, "height": 844})
            modal.get_by_test_id("close-player-btn").tap()
            expect(modal).not_to_be_attached()
        finally:
            context.close()


if __name__ == "__main__":
    run_media_test(make_subtitled_movie, prepare_movie, exercise)
