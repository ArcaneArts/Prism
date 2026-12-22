"""Check what two independent sign-ins see while real audio and video play."""

import sys

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import FILM, LONG_ALBUM, audio, go, listen_item, play_until, sign_in, wait_until, webm
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture


PLAYERS = "/api/v1/playback/players"
REPORT = "**/api/v1/playback/session/*/player"
SONG = LONG_ALBUM["title"]


def library(media):
    audio(media / "Music" / LONG_ALBUM["artist"] / LONG_ALBUM["album"] / f"01 {SONG}.mp3", 60, 290,
          tags={**LONG_ALBUM, "track": "1"})
    webm(media / "Movies" / f"{FILM} (2020)" / f"{FILM} (2020).webm", 45, 400)


def prepare(api):
    wait_until(lambda: listen_item(api, "track", SONG), 60, "indexed song")
    wait_until(lambda: any(movie["title"] == FILM for movie in api("GET", "/api/v1/watch/home")["recent_movies"]),
               60, "indexed movie")


def start_album(page):
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-albums").click()
    page.get_by_test_id(f"audio-card-{LONG_ALBUM['album']}").click(position={"x": 12, "y": 12})
    page.get_by_test_id("detail-play-btn").click()
    play_until(page, "prism-audio-element", 0.5)


def open_players(page):
    page.get_by_test_id("profile-switcher-btn").tap()
    page.get_by_test_id("open-players-btn").tap()
    dialog = page.get_by_test_id("players-dialog")
    expect(dialog).to_be_visible()
    return dialog


def stop_song(page):
    page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()


def discovery(ctx, _items):
    api = ctx["api"]
    first, source, _ = sign_in(ctx, "source")
    second, viewer, token = sign_in(ctx, "viewer", touch=True)
    viewer.set_viewport_size({"width": 390, "height": 844})
    dialog = open_players(viewer)
    expect(dialog).to_contain_text("Nothing playing")
    source.route(REPORT, lambda route: route.fulfill(status=503, body="unavailable"), times=1)
    start_album(source)
    rows = dialog.get_by_test_id("active-player")
    expect(rows).to_contain_text(SONG, timeout=10000)
    expect(rows).to_contain_text("Playing ·")
    expect(rows).not_to_contain_text("This device")
    expect(rows).not_to_contain_text("Mozilla/")
    status, headers, _ = api("GET", PLAYERS, token=token, raw=True)
    assert status == 200 and "no-store" in {key.lower(): value for key, value in headers.items()}["cache-control"]
    player, = api("GET", PLAYERS, token=token)
    assert set(player) == {"player_id", "current", "device_name", "platform", "playback", "title", "duration_ms"}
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
    assert local["player_id"] != remote["player_id"] == player["player_id"]
    assert local["device_name"] == remote["device_name"]
    capture(viewer, dialog, "players")
    stop_song(source)
    expect(rows).to_have_count(1)
    expect(rows).to_contain_text("This device")
    print("[ok] Identical song and browser names, distinct positions and players, only the stopped player left")

    go(source, "watch", "movies")
    source.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
    source.get_by_test_id("detail-play-btn").click()
    play_until(source, "prism-video-element", 1)
    expect(rows).to_have_count(2)
    expect(rows.last).to_contain_text(FILM)
    expect(rows.last).to_contain_text("Playing ·")
    source.get_by_test_id("prism-video-element").evaluate("video => { video.pause(); video.currentTime = 20.4; }")
    expect(rows.last).to_contain_text("Paused · 0:20")
    source.get_by_test_id("close-player-btn").click()
    expect(rows).to_have_count(1)
    expect(rows).to_contain_text(SONG)
    viewer.goto("about:blank")
    wait_until(lambda: not api("GET", PLAYERS), 5, "withdrawal on page exit")
    first.close()
    second.close()
    print("[ok] Remote video at 20s, closing the movie and leaving the page withdrew both players")


if __name__ == "__main__":
    run_media_test(library, prepare, discovery)
