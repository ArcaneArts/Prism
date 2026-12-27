"""Check what two independent sign-ins see while real audio and video play."""

import sys
import time

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from player_ui import MEDIA_KEYS, MOBILE_COMMANDS, desktop_key
from run_phase6_web_e2e import FILM, LONG_ALBUM, audio, go, listen_item, play_until, sign_in, wait_until, webm
from run_phase7_audio_e2e import attach_meter, hear, run_media_test, started_near, take_request
from run_phase7_listen_e2e import SESSION, attach_listen_meter
from run_phase7_web_e2e import capture


PLAYERS = "/api/v1/playback/players"
REPORT = "**/api/v1/playback/session/*/player"
SONG = LONG_ALBUM["title"]
SECOND = "High Water"


def library(media):
    for number, (title, frequency) in enumerate(((SONG, 290), (SECOND, 580)), 1):
        audio(media / "Music" / LONG_ALBUM["artist"] / LONG_ALBUM["album"] / f"{number:02} {title}.mp3", 60, frequency,
              tags={**LONG_ALBUM, "title": title, "track": str(number)})
    webm(media / "Movies" / f"{FILM} (2020)" / f"{FILM} (2020).webm", 45, 400)


def prepare(api):
    for title in (SONG, SECOND):
        wait_until(lambda: listen_item(api, "track", title), 60, f"indexed {title}")
    wait_until(lambda: any(movie["title"] == FILM for movie in api("GET", "/api/v1/watch/home")["recent_movies"]),
               60, "indexed movie")


def open_album(page):
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-albums").click()
    page.get_by_test_id(f"audio-card-{LONG_ALBUM['album']}").click(position={"x": 12, "y": 12})
    page.get_by_test_id("detail-play-btn").click()


def start_album(page):
    open_album(page)
    play_until(page, "prism-audio-element", 0.5)


def start_movie(page):
    go(page, "watch", "movies")
    page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    play_until(page, "prism-video-element", 1)


def open_players(page):
    page.get_by_test_id("profile-switcher-btn").tap()
    page.get_by_test_id("open-players-btn").tap()
    dialog = page.get_by_test_id("players-dialog")
    expect(dialog).to_be_visible()
    return dialog


def stop_song(page):
    page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()


def control_song(source, viewer, row, clock):
    def button(label):
        return row.get_by_role("button", name=label, exact=True)

    slider = row.get_by_role("slider")
    expect(button("Previous")).to_be_disabled()
    viewer.route(f"**{PLAYERS}/*/command", lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    button("Pause").tap()
    expect(row).to_contain_text("Couldn't reach the worker")
    assert not clock.evaluate("audio => audio.paused")
    started = time.monotonic()
    button("Pause").tap()
    wait_until(lambda: clock.evaluate("audio => audio.paused"), 9, "remote pause", 0.05)
    latency = time.monotonic() - started
    expect(row).to_contain_text("Paused ·")
    expect(slider).to_be_enabled()
    slider.press("Home")
    expect(row).to_contain_text("Paused · 0:00")
    assert clock.evaluate("audio => audio.paused && audio.currentTime < 0.1")
    expect(slider).to_be_enabled()
    slider.press("ArrowRight")
    expect(row).to_contain_text("Paused · 0:05")
    assert clock.evaluate("audio => Math.abs(audio.currentTime - 5) < 0.1")
    expect(slider).to_be_focused()
    button("Play").tap()
    play_until(source, "prism-audio-element", 5.3)
    first_tone = hear(clock, 290)
    expect(row).to_contain_text("Playing ·")
    deliveries = []

    def lose_first_reply(route):
        response = route.fetch()
        if response.status == 200 and response.json()["action"]["kind"] == "next":
            deliveries.append(response.json()["revision"])
            if len(deliveries) == 1:
                route.fulfill(status=503, body="lost reply")
                return
        route.fulfill(response=response)

    source.route(REPORT, lose_first_reply)
    began = time.monotonic()
    button("Next").tap()
    second_tone = hear(clock, 580)
    source.unroute(REPORT, lose_first_reply)
    assert len(deliveries) == 2 and deliveries[0] == deliveries[1], deliveries
    assert not clock.evaluate("audio => audio.paused")
    started_near(clock, 0, began)
    expect(row).to_contain_text(SECOND)
    expect(button("Next")).to_be_disabled()
    button("Previous").tap()
    hear(clock, 290)
    expect(row).to_contain_text(SONG)
    print(f"[ok] Recovered POST failure; pause in {latency:.2f}s, Home, +5s, play, redelivered Next and Previous ({first_tone}/{second_tone} Hz)")

    def disconnected(route):
        route.fulfill(status=503, body="unavailable")

    source.route(REPORT, disconnected)
    button("Pause").tap()
    expect(row).to_contain_text("Waiting for device")
    expect(slider).to_be_disabled()
    expect(row).to_contain_text("Device didn't respond", timeout=20_000)
    source.unroute(REPORT, disconnected)
    with source.expect_response(REPORT, timeout=30_000) as recovered:
        source.wait_for_function("document.querySelector('[data-testid=prism-audio-element]').currentTime > 8")
    assert recovered.value.status == 204 and not clock.evaluate("audio => audio.paused")
    button("Pause").tap()
    expect(row).to_contain_text("Paused ·")
    assert clock.evaluate("audio => audio.paused")
    button("Play").tap()
    expect(row).to_contain_text("Playing ·")
    print("[ok] Lost source expired in 8s, reconnect did not apply the stale pause; new pause and play succeeded")


def move_queue(ctx):
    first, source, _ = sign_in(ctx, "original")
    second, viewer, token = sign_in(ctx, "destination", touch=True)
    attach_listen_meter(viewer)
    with source.expect_response(SESSION) as opened:
        start_album(source)
    original = opened.value.json()
    source.get_by_test_id("mini-player-toggle").click()
    source.get_by_role("button", name="Forward 30s").click()
    source.get_by_role("button", name="Repeat: off").click()
    clock = source.get_by_test_id("prism-audio-element")
    source.wait_for_function("() => { const audio = document.querySelector('[data-testid=prism-audio-element]'); return audio && audio.paused && !audio.seeking && audio.readyState >= 2; }")
    position = clock.evaluate("audio => audio.currentTime")
    assert position >= 30
    dialog = open_players(viewer)
    row = dialog.get_by_test_id("active-player")
    expect(row).to_contain_text("Paused ·")
    move = dialog.get_by_role("button", name="Move here", exact=True)
    expect(move).to_be_visible(timeout=30_000)
    # A destination that never manages to report readiness must release
    # its staged queue without sending a command to the source.
    failed_reports = []

    def unavailable(route):
        failed_reports.append(route.request.post_data_json["playback"])
        route.fulfill(status=503, body="unavailable")

    viewer.route(REPORT, unavailable)
    move.tap()
    expect(dialog.get_by_role("alert")).to_contain_text("timed out", timeout=40_000)
    expect(viewer.get_by_test_id("mini-player")).not_to_be_visible()
    assert any(report and report["state"] == "paused" for report in failed_reports)
    assert clock.evaluate("audio => audio.paused && audio.currentTime") == position
    viewer.unroute(REPORT, unavailable)
    print("[ok] Missing destination readiness timed out and left the source paused")

    # Leave the background list refresh from the denied attempt hanging.
    # Confirmation of the next move must read fresh state independently.
    held = []
    viewer.route("**" + PLAYERS, lambda route: held.append(route), times=1)
    viewer.route(SESSION, lambda route: route.fulfill(status=403, body="denied"), times=1)
    move.tap()
    expect(dialog.get_by_role("alert")).to_contain_text("Couldn't move")
    assert clock.evaluate("audio => audio.paused && audio.currentTime") == position
    expect(viewer.get_by_test_id("mini-player")).not_to_be_visible()
    pending_list = take_request(viewer, held)
    stale = pending_list.fetch()
    assert stale.ok
    remote, = stale.json()
    assert not remote["current"] and remote["title"] == SONG
    with viewer.expect_response(SESSION) as accepted:
        move.tap()
    fresh = accepted.value.json()
    assert fresh["session_id"] != original["session_id"] and fresh["media_file_id"] == original["media_file_id"]
    expect(dialog).to_be_hidden(timeout=30_000)
    expect(clock).to_have_count(0, timeout=30_000)
    pending_list.fulfill(response=stale)
    # Keep the destination paused across two heartbeats and the late reply.
    viewer.wait_for_timeout(10_500)
    expect(dialog).to_be_hidden()
    expect(clock).to_have_count(0)
    local = viewer.get_by_test_id("prism-audio-element")
    actual = local.evaluate("audio => audio.paused && audio.readyState >= 2 && audio.currentTime")
    assert abs(actual - position) < .05, (actual, position)
    expect(viewer.get_by_role("button", name="Repeat: all")).to_be_visible()
    player, = ctx["api"]("GET", PLAYERS, token=token)
    assert player["current"] and player["title"] == SONG
    viewer.get_by_test_id("mini-player-toggle").click()
    first_tone = hear(local, 290)
    began = time.monotonic()
    viewer.get_by_test_id("mini-player").get_by_role("button", name="Next", exact=True).click()
    second_tone = hear(local, 580)
    assert not local.evaluate("audio => audio.paused")
    started_near(local, 0, began)
    print(f"[ok] Denied destination preserved source; fresh paused queue at {actual:.3f}s, repeat all, {first_tone}/{second_tone} Hz")
    stop_song(viewer)
    wait_until(lambda: not ctx["api"]("GET", PLAYERS), 5, "moved player stopped")
    first.close()
    second.close()


def playback_focus(ctx, _items):
    browser, page, token = sign_in(ctx, "focus")
    page.evaluate(MEDIA_KEYS)
    attach_listen_meter(page)
    clock = page.get_by_test_id("prism-audio-element")
    video = page.get_by_test_id("prism-video-element")

    def only_player(title, state):
        def matches():
            players = ctx["api"]("GET", PLAYERS, token=token)
            return [(player["title"], player["playback"]["state"]) for player in players] == [(title, state)]

        wait_until(matches, 5, f"only {title} {state}")
        assert page.evaluate("[navigator.mediaSession.metadata?.title, navigator.mediaSession.playbackState]") == [title, state]

    start_album(page)
    hear(clock, 290)
    page.get_by_role("button", name="Forward 30s").click()
    play_until(page, "prism-audio-element", 30)
    only_player(SONG, "playing")
    clock.evaluate("audio => { window.song = audio; window.songSource = audio.currentSrc; }")
    page.evaluate("window.queuedNext = mediaKeys.nexttrack; void 0")
    start_movie(page)
    assert clock.evaluate("audio => audio.paused"), "Listen still playing behind Watch"
    position = clock.evaluate("audio => audio.currentTime")
    assert position >= 30
    only_player(FILM, "playing")
    assert page.get_by_test_id("mini-player-toggle").evaluate("button => { button.focus(); return document.activeElement !== button; }")
    page.evaluate("queuedNext({}); mediaKeys.pause({}); mediaKeys.nexttrack({})")
    only_player(FILM, "paused")
    assert video.evaluate("video => video.paused")
    page.get_by_test_id("close-player-btn").click()
    only_player(SONG, "paused")
    expect(page.get_by_test_id("mini-player-toggle")).to_have_accessible_name("Play")
    assert clock.evaluate("audio => audio === song && audio.currentSrc === songSource && audio.paused && audio.currentTime") == position

    pending = []
    page.route(SESSION, lambda route: pending.append(route), times=1)
    page.get_by_test_id("detail-play-btn").click()
    cancelled = take_request(page, pending)
    page.get_by_test_id("close-player-btn").click()
    cancelled.fulfill(status=503, body="unavailable")
    expect(video).to_have_count(0)
    only_player(SONG, "paused")
    assert clock.evaluate("audio => audio === song && audio.currentSrc === songSource && audio.paused && audio.currentTime") == position
    page.evaluate("mediaKeys.play({})")
    play_until(page, "prism-audio-element", position + .25)
    hear(clock, 290)
    began = time.monotonic()
    page.evaluate("mediaKeys.nexttrack({})")
    hear(clock, 580)
    started_near(clock, 0, began)
    stop_song(page)
    page.wait_for_function("navigator.mediaSession.metadata === null && navigator.mediaSession.playbackState === 'none'")
    assert page.evaluate("Object.values(mediaKeys).every(handler => handler === null)")
    print(f"[ok] Watch paused Listen at {position:.3f}s; one active player, same song and position on return, Next at zero")

    page.route(SESSION, lambda route: pending.append(route), times=1)
    open_album(page)
    late = take_request(page, pending)
    start_movie(page)
    late.continue_()
    page.wait_for_function("document.querySelector('[data-testid=prism-audio-element]').readyState >= 2")
    assert clock.evaluate("audio => audio.paused && audio.currentTime === 0")
    only_player(FILM, "playing")
    page.evaluate("mediaKeys.seekto({seekTime: 9})")
    began = time.monotonic()
    position = play_until(page, "prism-video-element", 9)
    page.get_by_test_id("minimize-to-audio-btn").click()
    expect(video).to_have_count(0)
    hear(clock, 400)
    play_until(page, "prism-audio-element", position)
    actual = started_near(clock, position, began)
    only_player(FILM, "playing")
    stop_song(page)
    wait_until(lambda: not ctx["api"]("GET", PLAYERS), 5, "no players after audio-only stop")
    browser.close()
    print(f"[ok] Late song stayed paused behind Watch; Audio only continued the movie at {actual:.3f}s")


def room_profile_switch(ctx, _items):
    api = ctx["api"]
    kids = api("POST", "/api/v1/me/profiles", {
        "name": "Young viewer", "is_kids": True, "max_content_rating": "PG", "allow_unrated": False,
    })
    browser, page, token = sign_in(ctx, "room-switch")
    try:
        # A second tab shares the login. A different device (the setup API) does not.
        other = browser.new_page()
        other.goto(ctx["base"], wait_until="networkidle")
        expect(other.get_by_test_id("watch-tab")).to_be_visible()
        page.evaluate("""() => {
            window.links = [];
            window.WebSocket = class extends WebSocket {
                constructor(url, protocols) {
                    super(url, protocols);
                    if (!new URL(url).pathname.startsWith('/api/v1/watch-party/')) return;
                    links.push(this);
                    if (links.length === 2) this.addEventListener('message', event => {
                        event.stopImmediatePropagation();
                        if (JSON.parse(event.data).type === 'welcome') {
                            const deliver = this.onmessage;
                            window.releaseWelcome = () => deliver.call(this, event);
                        }
                    });
                }
            };
        }""")
        start_movie(page)
        page.get_by_test_id("watch-party-btn").click()
        expect(page.get_by_test_id("watch-party-invite-code")).to_be_visible()
        page.evaluate("links[0].close()")
        page.wait_for_function("typeof releaseWelcome === 'function'", timeout=30_000)
        expect(page.get_by_test_id("prism-video-element")).to_have_js_property("paused", True)
        other.get_by_test_id("profile-switcher-btn").click()
        other.get_by_test_id("profile-option-Young viewer").click()
        expect(other.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Young viewer")
        assert api("GET", "/api/v1/me/restrictions", token=token)["profile_id"] == kids["id"]
        assert api("GET", "/api/v1/me/restrictions")["profile_id"] is None
        page.evaluate("releaseWelcome()")
        expect(page.get_by_test_id("video-player-modal")).to_have_count(0)
        expect(page.get_by_test_id("profile-switcher-btn")).to_have_attribute("data-active-profile", "Young viewer")
        expect(page.get_by_test_id("watch-party-panel")).to_have_count(0)
        expect(page.get_by_test_id("nav-admin")).to_have_count(0)
        expect(page.get_by_text(FILM, exact=True)).to_have_count(0)
        assert page.evaluate("navigator.mediaSession.metadata === null && navigator.mediaSession.playbackState === 'none'")
        page.wait_for_timeout(2200)
        assert page.evaluate("links.length === 2 && links.every(socket => socket.readyState === 3)")
        assert not api("GET", "/api/v1/watch-party", token=token)
        print("[ok] Shared login switched during reconnect. Late welcome discarded, private player closed, no more attempts")
    finally:
        browser.close()


def desktop_controls(ctx, _items):
    browser, page, _ = sign_in(ctx, "desktop-keys")
    page.add_init_script("""{
        window.__TAURI_INTERNALS__ = {async invoke(command, args) {
            if (command === 'update_now_playing') window.nowPlaying = args;
            if (command === 'clear_now_playing') window.nowPlaying = null;
        }};
    }""")
    page.reload(wait_until="networkidle")
    clock = page.get_by_test_id("prism-audio-element")
    video = page.get_by_test_id("prism-video-element")

    def metadata(title, playing):
        page.wait_for_function("""([title, playing]) =>
            window.nowPlaying?.title === title && window.nowPlaying.playing === playing""",
                               arg=[title, playing], timeout=30_000)

    start_album(page)
    attach_meter(clock)
    hear(clock, 290)
    metadata(SONG, True)
    desktop_key(page, "toggle")
    wait_until(lambda: clock.evaluate("audio => audio.paused"), 3, "desktop toggle paused music")
    metadata(SONG, False)
    desktop_key(page, "seek", positionMs=12250)
    wait_until(lambda: clock.evaluate("audio => Math.abs(audio.currentTime - 12.25) < .05"), 3, "absolute music seek")
    desktop_key(page, "seekBy", deltaMs=-2250)
    wait_until(lambda: clock.evaluate("audio => Math.abs(audio.currentTime - 10) < .05"), 3, "relative music seek")
    page.wait_for_function("Math.abs(nowPlaying.positionMs - 10000) < 50 && nowPlaying.durationMs >= 60000", timeout=30_000)
    desktop_key(page, "play")
    play_until(page, "prism-audio-element", 10.2)
    start_movie(page)
    metadata(FILM, True)
    position = clock.evaluate("audio => audio.currentTime")
    desktop_key(page, "pause")
    metadata(FILM, False)
    desktop_key(page, "seek", positionMs=14250)
    wait_until(lambda: video.evaluate("video => video.paused && Math.abs(video.currentTime - 14.25) < .05"),
               3, "desktop seek paused video")
    page.wait_for_function("Math.abs(nowPlaying.positionMs - 14250) < 50", timeout=30_000)
    desktop_key(page, "next")
    desktop_key(page, "toggle")
    play_until(page, "prism-video-element", 14.5)
    page.get_by_test_id("close-player-btn").click()
    metadata(SONG, False)
    assert clock.evaluate("audio => audio.paused && audio.currentTime") == position
    desktop_key(page, "next")
    hear(clock, 580)
    metadata(SECOND, True)
    desktop_key(page, "previous")
    hear(clock, 290)
    desktop_key(page, "stop")
    expect(clock).to_have_count(0)
    assert page.evaluate("window.nowPlaying === null")
    browser.close()
    print("[ok] Desktop keys and Now Playing followed the song, video, paused queue, Next, Previous and Stop")


def phone_controls(ctx, _items):
    api = ctx["api"]
    password = "phone-room-password"
    user = api("POST", "/api/v1/admin/users", {
        "username": "viewer", "display_name": "Viewer", "password": password, "is_admin": False,
    })
    api("PUT", f"/api/v1/admin/users/{user['id']}/permissions", {"permissions": [
        {"library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False},
    ]})
    first, host, _ = sign_in(ctx, "phone-host")
    second, guest, _ = sign_in(ctx, "phone-guest", "viewer", password)
    phones = (host, guest)

    def metadata(page, title, playing):
        page.wait_for_function("""([title, playing, video]) =>
            remoteCommands.size === 1 && window.nowPlaying?.title === title &&
            nowPlaying.playing === playing && nowPlaying.video === video""", arg=[title, playing, title == FILM])

    def press(page, action, **args):
        page.evaluate("""event => {
            if (remoteCommands.size !== 1) throw Error('Wrong number of phone listeners');
            remoteCommands.values().next().value(event);
        }""", {"action": action, **args})

    def paused_at(page, seconds):
        page.wait_for_function("""seconds => {
            const video = document.querySelector('[data-testid=prism-video-element]');
            return video?.paused && !video.seeking && Math.abs(video.currentTime - seconds) < .12 &&
                Math.abs(window.nowPlaying?.positionMs - seconds * 1000) < 120;
        }""", arg=seconds)

    try:
        for page in phones:
            page.add_init_script(MOBILE_COMMANDS)
            page.reload(wait_until="networkidle")
        start_album(host)
        metadata(host, SONG, True)
        start_movie(host)
        metadata(host, FILM, True)
        song = host.get_by_test_id("prism-audio-element")
        position = song.evaluate("audio => audio.currentTime")
        press(host, "pause")
        metadata(host, FILM, False)
        press(host, "seek", positionMs=7100)
        paused_at(host, 7.1)
        host.evaluate("window.soloKey = remoteCommands.values().next().value; void 0")
        host.get_by_test_id("watch-party-btn").click()
        code = host.get_by_test_id("watch-party-invite-code").inner_text().strip()
        go(guest, "watch", "home")
        guest.get_by_test_id("join-watch-party-open").click()
        guest.get_by_test_id("join-watch-party-input").fill(code)
        guest.get_by_test_id("join-watch-party-btn").click()
        guest.get_by_test_id("wp-host-only-note").wait_for()
        for page in phones:
            metadata(page, FILM, False)
        press(host, "seek", positionMs=12500)
        for page in phones:
            paused_at(page, 12.5)
        host.evaluate("soloKey({action:'play'})")
        press(guest, "seek", positionMs=23000)
        press(guest, "play")
        host.get_by_test_id("watch-party-open-controls").click()
        expect(guest.get_by_test_id("wp-play-btn")).to_be_enabled()
        for page in phones:
            paused_at(page, 12.5)
        press(guest, "skipForward", intervalSeconds=3)
        for page in phones:
            paused_at(page, 15.5)
        press(guest, "play")
        for page in phones:
            play_until(page, "prism-video-element", 15.8)
            metadata(page, FILM, True)
        press(host, "stop")
        for page in phones:
            metadata(page, FILM, False)
        host.evaluate("window.roomKey = remoteCommands.values().next().value; void 0")
        host.get_by_test_id("wp-end-btn").click()
        guest.wait_for_function("remoteCommands.size === 0 && window.nowPlaying === null")
        host.get_by_test_id("watch-party-panel").wait_for(state="detached")
        host.get_by_test_id("close-player-btn").click()
        metadata(host, SONG, False)
        host.evaluate("roomKey({action:'play'})")
        assert song.evaluate("audio => audio.paused && audio.currentTime") == position
        press(host, "play")
        play_until(host, "prism-audio-element", position + .25)
        press(host, "stop")
        host.wait_for_function("window.nowPlaying === null")
        print("[ok] Phone bridge commands followed Watch Together permissions, cleared on closure and returned to Listen")
    finally:
        first.close()
        second.close()


def discovery(ctx, _items):
    api = ctx["api"]
    first, source, _ = sign_in(ctx, "source")
    second, viewer, token = sign_in(ctx, "viewer", touch=True)
    viewer.set_viewport_size({"width": 390, "height": 844})
    dialog = open_players(viewer)
    expect(dialog).to_contain_text("Nothing playing")
    source.route(REPORT, lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    attach_listen_meter(source)
    start_album(source)
    rows = dialog.get_by_test_id("active-player")
    expect(rows).to_contain_text(SONG, timeout=30_000)
    expect(rows).to_contain_text("Playing ·")
    expect(rows).not_to_contain_text("This device")
    expect(rows).not_to_contain_text("Mozilla/")
    status, headers, _ = api("GET", PLAYERS, token=token, raw=True)
    assert status == 200 and "no-store" in {key.lower(): value for key, value in headers.items()}["cache-control"]
    player, = api("GET", PLAYERS, token=token)
    assert set(player) == {"player_id", "current", "device_name", "platform", "playback", "title", "duration_ms", "controls"}
    assert set(player["controls"]) == {"revision", "observed_at_ms", "transport", "status"}
    assert player["controls"]["transport"] == {"kind": "queue", "previous": False, "next": True}
    assert set(player["playback"]) == {"state", "position_ms"}
    assert not player["current"] and player["title"] == SONG and player["playback"]["position_ms"] > 0
    source.get_by_test_id("mini-player-toggle").click()
    expect(rows).to_contain_text("Paused ·")
    source.get_by_role("button", name="Forward 30s").click()
    clock = source.get_by_test_id("prism-audio-element")
    paused = clock.evaluate("audio => Math.floor(audio.currentTime)")
    assert paused >= 30
    expect(rows).to_contain_text(f"Paused · 0:{paused}")
    viewer.route(f"**{PLAYERS}", lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    expect(dialog.get_by_role("alert")).to_be_visible()
    expect(rows).to_have_count(0)
    dialog.get_by_role("button", name="Try again").tap()
    expect(rows).to_contain_text(f"Paused · 0:{paused}")
    source.get_by_test_id("mini-player-toggle").click()
    play_until(source, "prism-audio-element", paused + 0.5)
    expect(rows).to_contain_text("Playing ·")
    control_song(source, viewer, rows, clock)
    viewer.keyboard.press("Escape")
    expect(dialog).to_be_hidden()
    expect(viewer.get_by_test_id("profile-switcher-btn")).to_be_focused()
    print(f"[ok] Live song, pause, seek to {paused}s, resume and recovery after separate report and list failures")

    viewer.set_viewport_size({"width": 1280, "height": 844})
    start_album(viewer)
    viewer.get_by_test_id("mini-player-toggle").click()
    dialog = open_players(viewer)
    expect(rows).to_have_count(2)
    expect(rows.first).to_contain_text("This device")
    expect(rows.first).to_contain_text("Paused · 0:0")
    expect(rows.last).not_to_contain_text("This device")
    expect(rows.last).to_contain_text("Playing ·")
    local, remote = api("GET", PLAYERS, token=token)
    assert local["current"] and not remote["current"] and local["title"] == remote["title"] == SONG
    assert len({local["player_id"], remote["player_id"], player["player_id"]}) == 3
    assert "controls" not in local and remote["controls"]["status"] == "ready"
    expect(rows.first.get_by_role("button")).to_have_count(0)
    assert local["device_name"] == remote["device_name"]
    capture(viewer, dialog, "players")
    stop_song(source)
    expect(rows).to_have_count(1)
    expect(rows).to_contain_text("This device")
    print("[ok] Identical song and browser names, distinct positions and players, only the stopped player left")

    start_movie(source)
    expect(rows).to_have_count(2)
    expect(rows.last).to_contain_text(FILM)
    expect(rows.last).to_contain_text("Playing ·")
    source.get_by_test_id("prism-video-element").evaluate("video => { video.pause(); video.currentTime = 20.4; }")
    expect(rows.last).to_contain_text("Paused · 0:20")
    expect(rows.last.get_by_role("button", name="Next")).to_have_count(0)
    slider = rows.last.get_by_role("slider")
    box = slider.bounding_box()
    slider.tap(position={"x": box["width"] / 3, "y": box["height"] / 2})
    video = source.get_by_test_id("prism-video-element")
    wait_until(lambda: video.evaluate("video => video.paused && !video.seeking && Math.abs(video.currentTime - 15) < 0.25"),
               9, "touch seek on remote movie")
    rows.last.get_by_role("button", name="Play", exact=True).tap()
    play_until(source, "prism-video-element", 15.5)
    rows.last.get_by_role("button", name="Pause", exact=True).tap()
    wait_until(lambda: video.evaluate("video => video.paused"), 9, "remote movie paused")
    expect(rows.first).to_contain_text("Paused · 0:0")
    print("[ok] Remote touch seek to 15s, play and pause on movie left local song paused at the start")
    source.get_by_test_id("close-player-btn").click()
    expect(rows).to_have_count(1)
    expect(rows).to_contain_text(SONG)
    viewer.goto("about:blank")
    wait_until(lambda: not api("GET", PLAYERS), 5, "withdrawal on page exit")
    first.close()
    second.close()
    print("[ok] Remote video at 20s, closing the movie and leaving the page withdrew both players")
    move_queue(ctx)
    playback_focus(ctx, _items)
    desktop_controls(ctx, _items)
    phone_controls(ctx, _items)
    room_profile_switch(ctx, _items)


if __name__ == "__main__":
    run_media_test(library, prepare, discovery)
