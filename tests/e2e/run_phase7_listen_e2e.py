"""Play converted songs and audiobook parts, recover failures and switch to direct play."""

import re
import subprocess
import sys
import time
from urllib.parse import urlsplit

sys.dont_write_bytecode = True

from playwright.sync_api import TimeoutError as PlaywrightTimeoutError

from run_phase6_web_e2e import audio, go, listen_item, media_state, sign_in, wait_until
from run_phase7_audio_e2e import hear, remote_seek, run_media_test, started_near, take_request


SONGS = [("Night Tide", 440, "256k"), ("Harbor Lights", 880, "64k")]
BOOK = "Through the Narrows"
LONG_BOOK, LONG_BOOK_SECONDS = "Quiet Hours", 7200
FILM, FILM_SECONDS = "Still Water", 300
PLAYER = "document.querySelector('[data-testid=prism-audio-element]')"
SESSION = "**/api/v1/playback/session"


def library(media):
    folder = media / "Music" / "Blue Shoal" / "Shorelines"
    for number, (title, frequency, rate) in enumerate(SONGS, 1):
        audio(folder / f"{number:02} {title}.mp3", 24, frequency,
              codec=("-c:a", "libmp3lame", "-b:a", rate),
              tags={"artist": "Blue Shoal", "album": "Shorelines", "title": title, "track": str(number)})
    for number, (seconds, frequency) in enumerate(((6, 330), (12, 660)), 1):
        audio(media / "Audiobooks" / BOOK / f"{number:02} - Chapter {number}.mp3", seconds, frequency,
              codec=("-c:a", "libmp3lame", "-b:a", "256k"),
              tags={"artist": "Casey Glass", "album": BOOK, "title": f"Chapter {number}",
                    "genre": "Audiobook", "track": str(number)})


def tracks(api):
    songs = [wait_until(lambda: listen_item(api, "track", title), 120, title)["id"] for title, _, _ in SONGS]
    book = wait_until(lambda: listen_item(api, "audiobook", BOOK), 120, BOOK)
    def both_parts():
        chapters = api("GET", f"/api/v1/items/{book['id']}")["chapters"]
        return chapters if len(chapters) >= 2 else None

    chapters = wait_until(both_parts, 120, "book chapters")
    assert len(chapters) == 2 and abs(chapters[1]["start_ms"] - 6000) < 100, chapters
    return songs, chapters


def attach_listen_meter(page):
    page.evaluate("""() => {
        const create = AudioContext.prototype.createMediaElementSource;
        AudioContext.prototype.createMediaElementSource = function(element) {
            const source = create.call(this, element);
            const meter = this.createAnalyser();
            meter.fftSize = 8192;
            meter.smoothingTimeConstant = 0;
            source.connect(meter);
            const bins = new Float32Array(meter.frequencyBinCount);
            element.tone = () => {
                meter.getFloatFrequencyData(bins);
                return Math.round(bins.indexOf(Math.max(...bins)) * this.sampleRate / meter.fftSize);
            };
            return source;
        };
    }""")


def listen(ctx, prepared):
    items, chapters = prepared
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Kids", "avatar": None, "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        "max_bitrate_bps": 128_000, "pin": None,
    })
    browser, page, token = sign_in(ctx, "listen-hls")
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None}, token=token)
    page.reload(wait_until="networkidle")
    attach_listen_meter(page)
    assets = []
    sessions = []
    stopped = []

    def record(response):
        path = urlsplit(response.url).path
        if path.endswith("/playback/session"):
            sessions.append(response)
        if "/transcode/" in path:
            if response.request.method == "DELETE":
                stopped.append((path.rsplit("/", 1)[1], response.status))
            else:
                # The private link stands alone: no account token in a header or the address.
                query = urlsplit(response.url).query
                private = "/native/" in path and (not query or re.fullmatch(r"_HLS_msn=\d+", query))
                assets.append((path.rsplit("/", 1)[1], response.status,
                               private and "authorization" not in response.request.headers))

    page.on("response", record)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    with page.expect_response(SESSION) as opening:
        for title, _, _ in SONGS:
            page.get_by_test_id(f"track-row-{title}").get_by_role("button", name="Add to queue").click()
    session = opening.value.json()
    assert opening.value.request.post_data_json["item_id"] == items[0]
    assert session["delivery"] == "worker_hls" and "128 kbps" in session["decision_reason"]
    element = page.get_by_test_id("prism-audio-element")
    page.wait_for_function(f"{PLAYER}.error || {PLAYER}.currentTime > 0.4", timeout=60_000)
    state = element.evaluate("audio => [audio.error?.code, audio.readyState, audio.duration, audio.currentTime]")
    print(f"[listen] {[response.json()['decision_reason'] for response in sessions]}, state {state}")
    assert not state[0] and state[1] >= 2 and abs(state[2] - 24) < 0.15, state
    assert len(sessions) <= 2
    if len(sessions) == 2:
        assert "Opus" in sessions[1].json()["decision_reason"]
        assert sessions[1].json()["media_file_id"] == session["media_file_id"]
    frequency = hear(element, 440)
    assert all(any(name.endswith(ext) for name, _, _ in assets) for ext in (".m3u8", ".mp4", ".m4s"))
    assert all(status == 200 and private for _, status, private in assets), assets
    print(f"[ok] {frequency} Hz after authenticated playlist, init and audio segments")
    toggle = page.get_by_test_id("mini-player-toggle")
    toggle.click()
    page.wait_for_function(f"{PLAYER}.paused")
    timeline = page.get_by_test_id("mini-player-scrub")
    with page.expect_response(SESSION) as seek:
        timeline.press("End")
    assert seek.value.ok, (seek.value.request.post_data_json['start_position_ms'], seek.value.status, seek.value.json().get('message'))
    assert abs(seek.value.json()["stream_start_ms"] - 23000) < 100
    page.wait_for_function(f"{PLAYER}.readyState >= 2 && !{PLAYER}.seeking && {PLAYER}.currentTime > 23.8", timeout=30_000)
    assert element.evaluate("audio => audio.paused")
    with page.expect_response(SESSION) as back:
        timeline.press("ArrowLeft")
    assert back.value.ok
    page.wait_for_function(f"{PLAYER}.readyState >= 2 && !{PLAYER}.seeking && Math.abs({PLAYER}.currentTime - 19) < 0.15")
    assert element.evaluate("audio => audio.paused")
    print("[ok] paused song reached End and rewound five seconds")
    held = []
    hold_segment = False

    def intercept_first_segment(route):
        nonlocal hold_segment
        if hold_segment:
            hold_segment = False
            held.append(route)
        else:
            route.continue_()

    first_segment = "**/transcode/**/seg_00000.m4s*"
    page.route(first_segment, intercept_first_segment)

    def seek_holding_segment(key):
        nonlocal hold_segment
        hold_segment = True
        with page.expect_response(SESSION) as start, page.expect_response("**/transcode/**/init.mp4*") as init:
            timeline.press(key)
        assert start.value.ok and init.value.ok and init.value.body()
        session_id = start.value.json()["session_id"]
        request = take_request(page, held)
        assert f"/{session_id}/native/" in init.value.url and f"/{session_id}/native/" in request.request.url
        return session_id, request

    session_id, request = seek_holding_segment("ArrowLeft")
    api("DELETE", f"/api/v1/transcode/{session_id}", token=token)
    # A playlist request that waits for the next segment may hear of it first and cancel this one.
    request.continue_()
    page.get_by_test_id("mini-player-subtitle").filter(has_text="stream ended").wait_for(timeout=30_000)
    before = len(sessions)
    with page.expect_response(SESSION) as retry:
        toggle.click()
    assert retry.value.ok and retry.value.request.post_data_json["item_id"] == items[0]
    assert abs(retry.value.request.post_data_json["start_position_ms"] - 14000) < 150
    page.wait_for_function(f"{PLAYER}.readyState >= 2 && {PLAYER}.currentTime > 14.2 && !{PLAYER}.paused")
    hear(element, 440)
    _, request = seek_holding_segment("Home")
    request.fulfill(status=403, body="forbidden")
    page.get_by_test_id("mini-player-subtitle").filter(has_text="no longer have access").wait_for(timeout=30_000)
    assert element.evaluate("audio => audio.paused && !audio.hasAttribute('src')")
    began = time.monotonic()
    with page.expect_response(SESSION) as direct:
        page.get_by_test_id("mini-player").get_by_role("button", name="Next", exact=True).click()
        page.get_by_test_id("mini-player-title").filter(has_text=SONGS[1][0]).wait_for(timeout=30_000)
    assert direct.value.json()["delivery"] == "worker_stream" and direct.value.request.post_data_json["item_id"] == items[1]
    assert not direct.value.request.post_data_json["start_position_ms"]
    frequency = hear(element, 880)
    position = started_near(element, 0, began)
    assert len(sessions) == before + 3, len(sessions)
    assert [response.json()["session_id"] for response in sessions[:-1]] == [job for job, _ in stopped]
    assert all(status == 204 for _, status in stopped), stopped
    page.unroute(first_segment, intercept_first_segment)
    print(f"[ok] stopped stream, manual retry at 14 s, denial, Next direct at {position:.2f} s ({frequency} Hz), {len(stopped)} jobs closed")
    page.get_by_test_id("browse-tile-audiobooks").click()
    page.get_by_test_id(f"audio-card-{BOOK}").click(position={"x": 12, "y": 12})
    page.get_by_test_id("play-audiobook-btn").click()
    hear(element, 330)
    toggle.click()
    page.wait_for_function(f"{PLAYER}.paused")
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("audio-speed-select").select_option("1.5")
    page.get_by_test_id("mini-player-expand").click()
    assert timeline.get_attribute("aria-valuemax") == "18"
    box = timeline.bounding_box()
    with page.expect_response(SESSION) as part:
        timeline.click(position={"x": box["width"] * 10 / 18, "y": box["height"] / 2})
    assert part.value.ok and part.value.json()["media_file_id"] == chapters[1]["media_file_id"]
    offset = part.value.request.post_data_json["start_position_ms"]
    assert abs(offset - 4000) < 150 and abs(part.value.json()["duration_ms"] - 12000) < 150, offset
    page.wait_for_function(f"{PLAYER}.readyState >= 2 && !{PLAYER}.seeking && Math.abs({PLAYER}.currentTime - 4) < 0.15")
    assert element.evaluate("audio => audio.paused && audio.playbackRate === 1.5")
    assert timeline.get_attribute("aria-valuenow") == "10"

    def book_paused():
        players = api("GET", "/api/v1/playback/players", token=token)
        return (len(players) == 1 and players[0]["title"] == BOOK and players[0]["current"]
                and players[0]["playback"]["state"] == "paused"
                and abs(players[0]["playback"]["position_ms"] - 10000) < 150)

    wait_until(book_paused, 5, "visible book position across files")
    assert api("GET", "/api/v1/playback/players") == []
    api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"], "pin": None})
    with page.expect_response(SESSION) as remote:
        remote_seek(api, BOOK, 2500)
    assert remote.value.ok and remote.value.json()["media_file_id"] == chapters[0]["media_file_id"]
    page.wait_for_function(f"{PLAYER}.paused && {PLAYER}.readyState >= 2 && !{PLAYER}.seeking && Math.abs({PLAYER}.currentTime - 2.5) < 0.15")
    wait_until(lambda: any(abs(row["playback"]["position_ms"] - 2500) < 150 for row in api("GET", "/api/v1/playback/players")),
               5, "first part after remote seek")
    with page.expect_response(SESSION) as later:
        remote_seek(api, BOOK, 10000)
    assert later.value.ok and later.value.json()["media_file_id"] == chapters[1]["media_file_id"]
    page.wait_for_function(f"{PLAYER}.paused && {PLAYER}.readyState >= 2 && !{PLAYER}.seeking && Math.abs({PLAYER}.currentTime - 4) < 0.15")
    assert element.evaluate("audio => audio.playbackRate === 1.5")
    wait_until(book_paused, 5, "second part after remote seek")
    print("[ok] Remote book seek crossed files twice while paused at 1.5×")
    with page.expect_response(SESSION) as earlier:
        timeline.press("ArrowLeft")
    assert earlier.value.ok and earlier.value.json()["media_file_id"] == chapters[0]["media_file_id"]
    page.wait_for_function(f"{PLAYER}.readyState >= 2 && !{PLAYER}.seeking && Math.abs({PLAYER}.currentTime - 5) < 0.15")
    began = time.monotonic()
    with page.expect_response(SESSION, timeout=30_000) as continued:
        toggle.click()
    assert continued.value.ok and continued.value.json()["media_file_id"] == chapters[1]["media_file_id"]
    assert not continued.value.request.post_data_json["start_position_ms"]
    frequency = hear(element, 660)
    assert element.evaluate("audio => !audio.paused && audio.playbackRate === 1.5")
    started_near(element, 0, began)
    with page.expect_response(lambda response: response.request.method == "DELETE" and "/transcode/" in response.url):
        page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
    jobs = [resp.json()["session_id"] for resp in sessions if resp.json()["delivery"] == "worker_hls"]
    assert [(job, 204) for job in jobs] == stopped, stopped
    wait_until(lambda: not api("GET", "/api/v1/playback/players", token=token), 5, "book player withdrawn")
    print(f"[ok] 10 s in book = {offset} ms in part 2; back to part 1, automatic advance at 1.5× ({frequency} Hz); {len(jobs)} jobs closed")
    browser.close()


def mixed_library(media):
    library(media)
    audio(media / "Podcasts" / "Night Signals" / "Episode 12 - The Long Wave.mp3", 24, 550)
    for number in range(3, 21):
        title = f"Current {number}"
        audio(media / "Music" / "Blue Shoal" / "Shorelines" / f"{number} {title}.mp3", 8, 210 + number,
              tags={"artist": "Blue Shoal", "album": "Shorelines", "title": title, "track": str(number)})


def mixed_progress(api):
    _, chapters = tracks(api)
    book = listen_item(api, "audiobook", BOOK)
    episode = wait_until(lambda: listen_item(api, "podcast_episode", "The Long Wave"), 120, "podcast")

    def all_songs():
        songs = api("GET", "/api/v1/listen/items?kind=track")
        return songs if len(songs) == 20 else None

    songs = wait_until(all_songs, 120, "twenty songs")
    positions = [(book, 10000), (episode, 5250)] + [(song, 2000) for song in songs]
    for item, position in positions:
        api("PUT", f"/api/v1/progress/{item['id']}", {
            "position_ms": position, "percent_complete": position / item["duration_ms"],
        })
    return book, chapters[1], episode


def check_browse_tabs(page):
    overview = page.get_by_role("tab", name="Overview", selected=True)
    overview.wait_for()
    size = page.viewport_size
    page.set_viewport_size({"width": 320, "height": 568})
    try:
        bottom = page.get_by_test_id("bottom-tab-bar").bounding_box()
        album = page.get_by_test_id("audio-card-Shorelines").bounding_box()
        assert album["y"] + album["height"] < bottom["y"]
        strip = page.get_by_role("tablist", name="Browse")
        assert strip.evaluate("row => new Set([...row.children].map(tab => tab.offsetTop)).size === 1")
        overview.focus()
        y = page.evaluate("scrollY")
        for key, label in [("End", "Audiobooks"), ("ArrowRight", "Overview"), ("ArrowLeft", "Audiobooks"),
                           ("Home", "Overview")]:
            page.keyboard.press(key)
            tab = strip.get_by_role("tab", name=label, selected=True)
            assert tab.evaluate("""tab => {
                const box = tab.getBoundingClientRect(), row = tab.parentElement.getBoundingClientRect();
                return tab === document.activeElement && box.left >= row.left && box.right <= row.right;
            }"""), label
            assert page.evaluate("scrollY") == y
        strip.get_by_role("tab", name="Albums").click()
        page.get_by_test_id("all-albums").wait_for()
        strip.get_by_role("tab", name="Overview").click()
        overview.wait_for()
    finally:
        page.set_viewport_size(size)


def resume_shelves(ctx, prepared):
    book, second, episode = prepared
    browser, page, _ = sign_in(ctx, "resume-shelves")
    try:
        attach_listen_meter(page)
        go(page, "listen", "music")
        heading = page.get_by_role("heading", name="Continue listening", exact=True)
        check_browse_tabs(page)
        assert not heading.count()
        for category, item, offset, tone in [
            ("audiobooks", book, 10000 - second["start_ms"], 660),
            ("podcasts", episode, 5250, 550),
        ]:
            page.get_by_test_id(f"browse-tile-{category}").click()
            heading.wait_for(timeout=30_000)
            card = heading.locator("../..").get_by_test_id(f"audio-card-{item['title']}-play")
            began = time.monotonic()
            with page.expect_response(SESSION) as opened:
                card.press("Enter")
            request = opened.value.request.post_data_json
            assert opened.value.ok and request["item_id"] == item["id"]
            assert abs(request["start_position_ms"] - offset) < 100, request["start_position_ms"]
            if category == "audiobooks":
                assert opened.value.json()["media_file_id"] == second["media_file_id"]
            element = page.get_by_test_id("prism-audio-element")
            measured = hear(element, tone)
            seconds = started_near(element, offset / 1000, began)
            print(f"[ok] After twenty newer songs, {category} resumed at {seconds:.3f} s in file, {measured} Hz")
            page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
            page.get_by_test_id("mini-player").wait_for(state="hidden")
    finally:
        browser.close()


def silent_library(media):
    """Two hours of silence as a book, and a still, silent film."""
    book = media / "Audiobooks" / LONG_BOOK / f"{LONG_BOOK}.m4b"
    film = media / "Movies" / f"{FILM} (2024)" / f"{FILM} (2024).mp4"
    silence = ["-f", "lavfi", "-i", "anullsrc=r=8000:cl=mono"]
    for path, inputs, seconds, output in [
        (book, silence, LONG_BOOK_SECONDS, [
            "-c:a", "aac", "-b:a", "8k", "-metadata", f"title={LONG_BOOK}", "-metadata", f"album={LONG_BOOK}",
            "-metadata", "artist=Casey Glass", "-metadata", "genre=Audiobook"]),
        (film, ["-f", "lavfi", "-i", "color=c=navy:size=160x90:rate=5", *silence], FILM_SECONDS, [
            "-c:v", "libx264", "-preset", "ultrafast", "-g", "10", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"]),
    ]:
        path.parent.mkdir(parents=True)
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", *inputs, "-t", str(seconds), *output,
                        "-movflags", "+faststart", str(path)], check=True)


def long_titles(api):
    book = wait_until(lambda: listen_item(api, "audiobook", LONG_BOOK), 90, "the long book")
    film = wait_until(lambda: next((item for item in api("GET", "/api/v1/watch/home")["recent_movies"]
                                    if item["title"] == FILM), None), 90, "the film")
    assert abs(book["duration_ms"] - LONG_BOOK_SECONDS * 1000) < 2000, book["duration_ms"]
    return book, film


def finished_titles(ctx, prepared):
    """A long book is finished at its end, not at 95 %, and a finished title plays from the top."""
    api = ctx["api"]
    book, film = prepared
    browser, page, _ = sign_in(ctx, "finished-titles")
    heading = page.get_by_role("heading", name="Continue listening", exact=True)
    audio_player = page.get_by_test_id("prism-audio-element")
    stream = {"start": 0}

    def leave_at(item, seconds, completed=None):
        return api("PUT", f"/api/v1/progress/{item['id']}", {
            "position_ms": seconds * 1000, "percent_complete": seconds * 1000 / item["duration_ms"],
            "completed": completed,
        })

    def progress(item):
        return api("GET", f"/api/v1/items/{item['id']}")["summary"]["progress"]

    def session_from(button):
        try:
            with page.expect_response(SESSION, timeout=60000) as opened:
                button.press("Enter")
        except PlaywrightTimeoutError:
            raise AssertionError("nothing played", page.evaluate("document.activeElement?.outerHTML?.slice(0, 200)"),
                                 page.get_by_test_id("mini-player").all_inner_texts(), page.inner_text("main")[:400]) from None
        request = opened.value.request.post_data_json
        assert opened.value.ok, opened.value.status
        stream["start"] = (opened.value.json().get("stream_start_ms") or 0) / 1000
        return request["item_id"], request["start_position_ms"] or 0

    def plays_near(seconds):
        """The player moves on from `seconds`, within a minute of it."""
        def spot():
            page.wait_for_timeout(100)
            state = media_state(page, "prism-audio-element")
            return state and not state["paused"] and seconds + 0.5 < stream["start"] + state["t"] < seconds + 60

        wait_until(spot, 90, f"the book to play from {seconds} s", interval_s=0)

    def open_books():
        page.reload()
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-audiobooks").click()
        page.get_by_test_id(f"audio-card-{LONG_BOOK}").last.wait_for()

    def stop_audio():
        page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
        page.get_by_test_id("mini-player").wait_for(state="hidden")

    def search_play(item):
        page.keyboard.press("Control+k")
        page.get_by_test_id("global-search-input").fill(item["title"])
        return page.get_by_test_id(f"search-play-{item['id']}")

    try:
        # 96 % in, with almost five minutes left. An older player calls that finished.
        left_at = 6912
        assert not leave_at(book, left_at, True)["completed"]
        open_books()
        heading.wait_for()
        card = heading.locator("../..").get_by_test_id(f"audio-card-{LONG_BOOK}-play")
        assert session_from(card) == (book["id"], left_at * 1000)
        plays_near(left_at)
        audio_player.evaluate("audio => { audio.currentTime = audio.duration - 2; }")
        done = wait_until(lambda: (lambda p: p if p["completed"] else None)(progress(book)), 60, "the end of the book")
        assert done["play_count"] == 1, done
        # The player goes back to the start and waits there.
        wait_until(lambda: page.wait_for_timeout(100) or audio_player.evaluate(
            "audio => audio.readyState > 0 && audio.paused && audio.currentTime < 1"), 60, "the start of the book", interval_s=0)
        page.get_by_test_id("mini-player-toggle").click()
        stream["start"] = 0
        plays_near(0)
        again = wait_until(lambda: (lambda p: p if not p["completed"] else None)(progress(book)), 60, "the second listen")
        assert 0 < again["position_ms"] < 60_000 and again["play_count"] == 1, again
        stop_audio()
        print(f"[ok] {LONG_BOOK} resumed at {left_at} s, was finished at its end and started over at {again['position_ms']} ms")

        for name, start in [
            ("its card", lambda: page.get_by_test_id(f"audio-card-{LONG_BOOK}-play").last),
            ("its page", lambda: page.get_by_test_id(f"audio-card-{LONG_BOOK}").last.click(position={"x": 12, "y": 12})
             or page.get_by_test_id("play-audiobook-btn")),
            ("search", lambda: search_play(book)),
        ]:
            assert leave_at(book, LONG_BOOK_SECONDS - 20)["completed"]
            open_books()
            assert not heading.count(), "a finished book is still under Continue listening"
            assert session_from(start()) == (book["id"], 0), name
            stop_audio()
        assert not leave_at(book, 3600)["completed"]
        open_books()
        heading.wait_for()
        assert session_from(card) == (book["id"], 3_600_000)
        stop_audio()
        print("[ok] The finished book started at 0:00 from its card, its page and search, then resumed at 3600 s")

        for name, start in [
            ("its card", lambda: page.get_by_test_id(f"media-card-{FILM}-play").first),
            ("search", lambda: search_play(film)),
        ]:
            for seconds, expected in ((290, 0), (120, 120_000)):
                assert leave_at(film, seconds)["completed"] == (expected == 0)
                page.reload()
                go(page, "watch")
                page.get_by_test_id(f"media-card-{FILM}").first.wait_for()
                assert session_from(start()) == (film["id"], expected), (name, seconds)
                page.get_by_test_id("close-player-btn").press("Enter")
                page.get_by_test_id("close-player-btn").wait_for(state="detached")
        print("[ok] The finished film started at 0:00 from its card and search, and an unfinished one where it was left")
    finally:
        browser.close()


if __name__ == "__main__":
    run_media_test(silent_library, long_titles, finished_titles)
    run_media_test(mixed_library, mixed_progress, resume_shelves)
    run_media_test(library, tracks, listen, pace_hls=True)
