"""Offline spoken-word bookmarks, a worker restart and playback on a second device."""

from pathlib import Path

from playwright.sync_api import expect

from run_phase6_web_e2e import audio, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import hear, run_media_test
from run_phase7_listen_e2e import BOOK, PLAYER, SESSION, attach_listen_meter, library, tracks
from run_phase7_offline_notes_e2e import edit


def spoken_library(media):
    library(media)
    audio(media / "Podcasts" / "Night Signals" / "Episode 12 - The Long Wave.mp3", 24, 550)


def prepare(api):
    _, chapters = tracks(api)
    book = listen_item(api, "audiobook", BOOK)
    episode = wait_until(lambda: listen_item(api, "podcast_episode", "The Long Wave"), 120, "podcast")
    return book["id"], chapters, episode["id"]


def play_paused(page, item, book):
    page.get_by_test_id("browse-tile-audiobooks" if book else "browse-tile-podcasts").click()
    button = page.get_by_test_id(f"audio-card-{BOOK}-play").last if book else page.get_by_test_id("play-podcast-0")
    with page.expect_response(SESSION) as session:
        button.click()
    assert session.value.ok and session.value.request.post_data_json["item_id"] == item
    element = page.get_by_test_id("prism-audio-element")
    hear(element, 330 if book else 550)
    page.get_by_test_id("mini-player-toggle").click()
    page.wait_for_function(f"{PLAYER}.paused")
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("audio-bookmark-btn").wait_for()
    return element


def stop(page):
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
    page.get_by_test_id("mini-player").wait_for(state="hidden")


def download_notes(page):
    with page.expect_download() as export:
        page.get_by_test_id("annotations-export-md").click()
    return Path(export.value.path()).read_text()


def offline_audio(ctx, prepared):
    book, chapters, episode = prepared
    api = ctx["api"]
    browser, page, _ = sign_in(ctx, "offline-audio")
    bookmarks = []
    try:
        attach_listen_meter(page)
        go(page, "listen", "music")
        for item, note in [(book, "At the lighthouse"), (episode, "Forecast")]:
            path = f"/api/v1/items/{item}/annotations"
            element = play_paused(page, item, item == book)
            timeline = page.get_by_test_id("now-playing-scrub")
            # Seek from zero in five-second steps, crossing into the second file for the book.
            for target in ([0, 5000, 10000] if item == book else [0, 5000]):
                timeline.press("ArrowRight" if target else "Home")
                base = chapters[1]["start_ms"] if item == book and target == 10000 else 0
                expect(timeline).to_have_attribute("data-position-ms", str(target))
                page.wait_for_function(f"{PLAYER}.paused && {PLAYER}.readyState >= 2 && !{PLAYER}.seeking && "
                                       f"Math.abs({PLAYER}.currentTime * 1000 - {target - base}) < 150", timeout=30_000)
            clock = element.evaluate("el => Math.round(el.currentTime * 1000)") + base
            browser.set_offline(True)
            page.get_by_test_id("audio-bookmark-btn").press("Enter")
            edit(page, note)
            expect(page.get_by_test_id("annotations-pending")).to_be_visible()
            markdown = download_notes(page)
            assert note in markdown and f"0:00:{target // 1000:02}" in markdown
            assert not api("GET", path)["annotations"]
            page.get_by_test_id("mini-player-expand").click()
            browser.set_offline(False)
            marks = wait_until(lambda: page.wait_for_timeout(30) or api("GET", path)["annotations"],
                               10, "bookmark replay with panel closed", interval_s=0, exact=True)
            mark, = marks
            assert mark["kind"] == "bookmark" and mark["note_markdown"] == note
            assert mark["locator"]["type"] == "audio_time"
            position = mark["locator"]["position_ms"]
            assert abs(position - clock) < 150, (clock, position)
            if item == book:
                assert mark["chapter_title"] == chapters[1]["title"]
                assert f"## {chapters[1]['title']}\n" in markdown
            bookmarks.append((item, mark["id"], note, position, markdown))
            print(f"[ok] {note} exported offline and synced once at {position} ms, player clock {clock} ms")
            page.get_by_test_id("mini-player-expand").click()
            timeline.press("Home")
            page.wait_for_function(f"{PLAYER}.paused && {PLAYER}.readyState >= 2 && {PLAYER}.currentTime < 0.2")
            stop(page)
            api("PUT", f"/api/v1/progress/{item}", {"position_ms": 1000, "percent_complete": 0.05})
    finally:
        browser.close()
    return book, chapters, bookmarks


def after_restart(ctx, saved):
    book, chapters, bookmarks = saved
    browser, page, _ = sign_in(ctx, "audio-after-restart")
    try:
        attach_listen_meter(page)
        go(page, "listen", "music")
        for item, annotation, text, position, markdown in bookmarks:
            element = play_paused(page, item, item == book)
            mark = page.get_by_test_id("annotation-" + annotation)
            expect(mark.get_by_test_id("annotation-note")).to_have_text(text)
            expect(page.get_by_test_id("annotations-panel")).to_have_attribute("data-count", "1")
            assert download_notes(page) == markdown
            jump = mark.get_by_test_id("annotation-jump")
            if item == book:
                with page.expect_response(SESSION, timeout=30_000) as opened:
                    jump.press("Enter")
                assert opened.value.json()["media_file_id"] == chapters[1]["media_file_id"]
                position -= chapters[1]["start_ms"]
            else:
                jump.press("Enter")
            page.wait_for_function(f"{PLAYER}.paused && {PLAYER}.readyState >= 2 && !{PLAYER}.seeking && "
                                   f"Math.abs({PLAYER}.currentTime * 1000 - {position}) < 150", timeout=30_000)
            page.get_by_test_id("mini-player-toggle").click()
            measured = hear(element, 660 if item == book else 550)
            print(f"[ok] After restart, second browser jumped to {text} while paused and decoded {measured} Hz")
            stop(page)
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(spoken_library, prepare, offline_audio, after_restart=after_restart)
