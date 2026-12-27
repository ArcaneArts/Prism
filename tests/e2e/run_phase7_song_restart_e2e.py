"""Choose scanned and imported songs from the beginning on both sides of a worker restart."""

import sys
import time

sys.dont_write_bytecode = True

from run_phase2_web_e2e import PLAIN_START_SCRIPT
from run_phase5_web_e2e import start_import
from run_phase6_web_e2e import audio, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import hear, run_media_test, started_near
from run_phase7_import_e2e import local_library
from run_phase7_listen_e2e import SESSION, attach_listen_meter


def library(media):
    audio(media / "Music" / "Blue Shoal" / "Shorelines" / "01 Night Tide.mp3", 24, 440,
          tags={"artist": "Blue Shoal", "album": "Shorelines", "title": "Night Tide", "track": "1"})


def track(api, title):
    return wait_until(lambda: listen_item(api, "track", title), 120, title)["id"]


def play_songs(page, api, songs, *, fresh=False):
    attach_listen_meter(page)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    bar = page.get_by_test_id("mini-player")
    element = page.get_by_test_id("prism-audio-element")
    for title, item_id, hz in songs:
        if fresh:
            progress = listen_item(api, "track", title)["progress"]
            assert progress and progress["position_ms"] > 2000 and not progress["completed"], (title, progress)
        row = page.get_by_test_id(f"track-row-{title}")
        began = time.monotonic()
        with page.expect_response(SESSION) as opened:
            row.get_by_role("button", name=f"Play {title}", exact=True).click()
        request = opened.value.request.post_data_json
        assert opened.value.ok and request["item_id"] == item_id, (opened.value.status, request["item_id"])
        assert request["start_position_ms"] in (None, 0), (title, request["start_position_ms"])
        measured = hear(element, hz)
        position = started_near(element, 0, began)
        assert bar.get_by_test_id("mini-player-title").inner_text() == title
        print(f"[ok] {title} at {position:.3f} s, {measured} Hz")
        if not fresh:
            # Let the player save a real position for the next device to ignore on explicit Play.
            wait_until(lambda: (listen_item(api, "track", title)["progress"] or {}).get("position_ms", 0) > 2000,
                       30, f"{title} playback progress")
        bar.get_by_role("button", name="Stop", exact=True).click()
        bar.wait_for(state="hidden")


def before_restart(ctx, scanned):
    api, root = ctx["api"], ctx["worker_log"].parent
    target = local_library(api, root / "Inbox")
    upload = root / "01 - Foam.mp3"
    audio(upload, 24, 880, tags={"artist": "Blue Shoal", "album": "Shorelines", "title": "Foam", "track": "1"})
    browser, page, _ = sign_in(ctx, "songs")
    try:
        start_import(page, [upload], target)
        page.get_by_test_id(f"import-done-{upload.name}").wait_for(timeout=60_000)
        songs = [("Night Tide", scanned, 440), ("Foam", track(api, "Foam"), 880)]
        play_songs(page, api, songs)
        return songs
    finally:
        browser.close()


def after_restart(ctx, songs):
    # Keep launch restoration separate from choosing a song in Browse.
    browser, page, _ = sign_in(ctx, "fresh-songs", new_device=True, init_script=PLAIN_START_SCRIPT)
    try:
        play_songs(page, ctx["api"], songs, fresh=True)
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(library, lambda api: track(api, "Night Tide"), before_restart, after_restart=after_restart)
