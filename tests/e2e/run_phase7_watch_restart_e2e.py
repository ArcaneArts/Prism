"""Resume scanned and uploaded Watch titles on a second client after a worker restart."""

import subprocess
import sys
import time
from pathlib import Path

sys.dont_write_bytecode = True

from run_phase5_web_e2e import import_files
from run_phase6_web_e2e import go, sign_in, wait_until, webm
from run_phase7_audio_e2e import VIDEO, run_media_test, started_near
from run_phase7_import_e2e import catalog, local_library


# Explicit show IDs let the worker identify both episodes offline.
SCANNED = (
    ("movie", "Daylight Signal", "Movies/Daylight Signal (2024).webm"),
    ("episode", "Orbital Flight", "TV/Orbital Flight {tmdb-77709}/Season 01/Orbital Flight - S01E01.webm"),
    ("podcast_episode", "The Long Wave", "Podcasts/Night Signals/Episode 12 - The Long Wave.webm"),
)
UPLOADED = (
    ("movie", "Early Tide", "Early Tide (2023).webm"),
    ("episode", "Harbor Lights", "Harbor Lights - S01E02 {tmdb-77712}.webm"),
    ("podcast_episode", "Storage Engines", "Episode 01 - Storage Engines.webm"),
)


def library(media):
    for index, (_, _, path) in enumerate(SCANNED):
        webm(media / path, 16, 330 + 40 * index)

    # Import All receives bare filenames, so give the podcast its show and genre in the container.
    for index, (kind, _, name) in enumerate(UPLOADED):
        path = media.parent / name
        webm(path, 16, 510 + 40 * index)
        if kind == "podcast_episode":
            source = path.rename(media.parent / "source.webm")
            subprocess.run([
                "ffmpeg", "-nostdin", "-v", "error", "-i", source, "-c", "copy",
                "-metadata", "genre=Podcast", "-metadata", "album=Systems Live",
                "-metadata", f"title={path.stem}", path,
            ], check=True)


def indexed(api, library_id, fixtures):
    def ready():
        rows = catalog(api, library_id)
        result = []
        for kind, title, path in fixtures:
            row = rows[Path(path).name]
            assert (row.kind, row.tab) == (kind, "watch"), row
            if kind == "podcast_episode":
                meta = api("GET", f"/api/v1/items/{row.item}")["podcast_meta"]
                expected = ("Night Signals", 12) if fixtures == SCANNED else ("Systems Live", 1)
                assert meta["is_video"] and (meta["show_name"], meta["episode_number"]) == expected, meta
            result.append((title, row))
        return result

    return wait_until(ready, 120, "a movie, TV episode and video podcast in " + library_id)


def prepare(api):
    scanned, = api("GET", "/api/v1/libraries")
    return indexed(api, scanned["id"], SCANNED)


def play(page, button, row, position_ms=0):
    began = time.monotonic()
    with page.expect_response("**/api/v1/playback/session", timeout=60_000) as opened:
        button.click()
    request = opened.value.request.post_data_json
    assert opened.value.ok and request["item_id"] == row.item, row
    assert opened.value.json()["media_file_id"] == row.file, row
    assert (request["start_position_ms"] or 0) == position_ms, (row, request["start_position_ms"], position_ms)
    video = page.get_by_test_id(VIDEO)
    # Compare decoded pixels as well as the clock. A frozen frame with playing audio must fail.
    page.wait_for_function("""v => {
        if (v.paused || v.error || v.seeking || v.readyState < 2 || v.videoWidth !== 320) return false;
        if (v.sample && v.currentTime < v.sample.at + 0.25) return false;
        const canvas = document.createElement('canvas');
        canvas.width = 80;
        canvas.height = 45;
        canvas.getContext('2d').drawImage(v, 0, 0, 80, 45);
        const pixels = canvas.toDataURL();
        if (!v.sample) v.sample = {at: v.currentTime, pixels};
        return pixels !== v.sample.pixels;
    }""", arg=video.element_handle(), timeout=60_000)
    started_near(video, position_ms / 1000, began)
    return video


def close_player(page):
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached")


def exercise(ctx, scanned):
    api, root = ctx["api"], ctx["worker_log"].parent
    inbox = local_library(api, root / "Inbox")
    browser, page, _ = sign_in(ctx, "watch-import")
    saved = {}
    try:
        import_files(page, [root / name for _, _, name in UPLOADED])
        uploaded = indexed(api, inbox, UPLOADED)
        go(page, "watch", "home")
        for target, (title, row) in enumerate(scanned + uploaded, 4):
            if row.kind == "episode":
                page.get_by_test_id(f"media-card-{title}").click(position={"x": 20, "y": 20})
                button = page.get_by_test_id("show-episodes").locator('[data-testid^="play-episode-"]')
            else:
                shelf = page.get_by_test_id("watch-video-podcasts-section") if row.kind == "podcast_episode" else page
                button = shelf.get_by_test_id(f"media-card-{title}-play")
            video = play(page, button, row)
            video.evaluate("(v, t) => { v.pause(); v.currentTime = t; }", target)
            page.wait_for_function("([v, t]) => !v.seeking && v.readyState >= 2 && Math.abs(v.currentTime - t) < .1",
                                   arg=[video.element_handle(), target])
            close_player(page)
            if row.kind == "episode":
                page.get_by_test_id("detail-back").click()

            def stored():
                progress = api("GET", f"/api/v1/items/{row.item}")["summary"]["progress"]
                assert not progress["completed"] and abs(progress["position_ms"] - target * 1000) < 120, progress
                return progress["position_ms"]

            saved[row.item] = (row, wait_until(stored, 20, f"{title} at {target} s"))
        assert len(saved) == 6
        return saved
    finally:
        browser.close()


def after_restart(ctx, saved):
    browser, page, token = sign_in(ctx, "watch-resume")
    try:
        home = ctx["api"]("GET", "/api/v1/watch/home", token=token)
        continuing = {item["id"]: item for item in home["continue_watching"]}
        assert continuing.keys() == saved.keys(), continuing.keys()
        shelf = page.get_by_test_id("watch-continue")
        for item_id, (row, position) in saved.items():
            item = continuing[item_id]
            assert item["progress"]["position_ms"] == position, item
            play(page, shelf.get_by_test_id(f"media-card-{item['title']}-play"), row, position)
            close_player(page)
            print(f"[ok] Second client resumed {item['title']} at {position} ms with moving video")
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(library, prepare, exercise, after_restart=after_restart)
