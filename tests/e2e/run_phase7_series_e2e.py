"""Remember a show's soundtrack across Up Next, file layouts and devices."""

import subprocess
import tempfile
from pathlib import Path

from run_phase6_web_e2e import ADMIN_PASSWORD, episodes_of, go, sign_in, wait_until
from run_phase7_audio_e2e import VIDEO, add_subtitles, attach_meter, hear, make_movie, run_media_test
from run_phase7_mpv_e2e import ADAPTER, native_engine


SHOW = "Orbital Flight"
SESSION = "**/api/v1/playback/session"


def series(media):
    root = media / "TV" / f"{SHOW} (2024) {{tmdb-77709}}"
    season = root / "Season 01"
    season.mkdir(parents=True)
    (root / "tvshow.nfo").write_text(f"<tvshow><title>{SHOW}</title><tmdbid>77709</tmdbid></tvshow>")
    layouts = [
        ["eng", "fra"],
        ["eng", "deu", "fre"],
        ["eng", "deu"],
        ["fra", "eng"],
    ]
    with tempfile.TemporaryDirectory(dir=media.parent) as temp:
        source = make_movie(Path(temp))
        for number, languages in enumerate(layouts, 1):
            stem = f"{SHOW} - S01E{number:02} - Flight {number}"
            clip = season / f"{stem}.webm"
            command = ["ffmpeg", "-nostdin", "-v", "error", "-i", str(source), "-map", "0:v", "-c", "copy"]
            for index, language in enumerate(languages):
                audio = 1 if language in ("fra", "fre") else 0
                command += ["-map", f"0:a:{audio}", f"-metadata:s:a:{index}", f"language={language}",
                            f"-metadata:s:a:{index}", "title=", f"-disposition:a:{index}", "default" if not index else "0"]
            subprocess.run([*command, str(clip)], check=True)
            add_subtitles(clip)
            (season / f"{stem}.nfo").write_text(
                f"<episodedetails><title>Flight {number}</title><season>1</season><episode>{number}</episode>"
                "<tmdbid>77709</tmdbid></episodedetails>")


def prepare(api):
    episodes = wait_until(lambda: (lambda items: items if len(items) == 4 else None)(episodes_of(api, SHOW)),
                          45, "four episodes")
    for episode in episodes:
        def ready():
            files = api("GET", f"/api/v1/items/{episode['id']}")["files"]
            return any(len(file.get("audio_streams", [])) >= 2 for file in files)

        wait_until(ready, 20, "probed episode")
    return {episode["episode_number"]: episode["id"] for episode in episodes}


def play(page, number):
    go(page, "watch", "shows")
    page.get_by_test_id(f"media-card-{SHOW}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10000)
    with page.expect_response(SESSION) as opened:
        page.get_by_test_id(f"play-episode-S01E{number:02}").click()
    return opened.value


def check_audio(page, index, frequency):
    video = page.get_by_test_id(VIDEO)
    video.evaluate("video => video.play()")
    if not video.evaluate("video => !!video.tone"):
        attach_meter(video)
    measured = hear(video, frequency)
    selected = page.get_by_role("combobox", name="Audio track", exact=True).input_value()
    assert selected == str(index), (selected, index)
    print(f"[ok] Audio stream {index} decoded at {measured} Hz")
    return video


def check_profile(ctx, episodes, series_tracks):
    api = ctx["api"]
    prefs = f"/api/v1/items/{series_tracks['series_id']}/prefs"
    main = series_tracks["profile_key"]
    assert api("GET", prefs)["audio_language"] == "fr"
    assert api("PUT", prefs, {"skip_silence": True})["audio_language"] == "fr"
    for tag in ("und", "mul", "123", "", "not a language"):
        body = {"expected_profile_key": main, "audio_language": tag}
        assert api("PUT", prefs, body, raw=True)[0] == 400
    body = {"expected_profile_key": main, "audio_language": "eng"}
    assert api("PUT", f"/api/v1/items/{episodes[1]}/prefs", body, raw=True)[0] == 400
    api("POST", "/api/v1/me/profiles", {
        "name": "Reader", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
    })
    browser, page, token = sign_in(ctx, "other-profile")
    page.get_by_test_id("profile-switcher-btn").click()
    page.get_by_test_id("profile-option-Reader").click()
    page.locator('[data-testid="profile-switcher-btn"][data-active-profile="Reader"]').wait_for(timeout=8000)
    assert api("PUT", prefs, body, token=token, raw=True)[0] == 409
    assert not api("GET", prefs, token=token).get("audio_language")
    assert play(page, 2).json()["delivery"] == "worker_stream"
    check_audio(page, 1, 440)
    assert api("GET", prefs)["audio_language"] == "fr"
    page.get_by_test_id("close-player-btn").click()
    browser.close()
    print("[ok] A new profile heard the file default and rejected the previous profile's delayed update")


def check_member(ctx, series_tracks):
    api = ctx["api"]
    member = api("POST", "/api/v1/admin/users", {
        "username": "listener", "display_name": "Listener", "password": ADMIN_PASSWORD, "is_admin": False,
    })
    grants = f"/api/v1/admin/users/{member['id']}/permissions"
    api("PUT", grants, {"permissions": [{
        "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]})
    browser, _, token = sign_in(ctx, "member", username="listener")
    prefs = f"/api/v1/items/{series_tracks['series_id']}/prefs"
    assert not api("GET", prefs, token=token).get("audio_language")
    body = {"expected_profile_key": member["id"], "audio_language": "en"}
    assert api("PUT", prefs, body, token=token)["audio_language"] == "en"
    api("PUT", grants, {"permissions": []})
    assert api("GET", prefs, token=token, raw=True)[0] == 403
    assert api("PUT", prefs, body, token=token, raw=True)[0] == 403
    assert api("GET", prefs)["audio_language"] == "fr"
    browser.close()
    print("[ok] A member's language was private and both read and write access ended with the grant")


def check_desktop(ctx, series_tracks):
    with native_engine(ctx["base"]) as send:
        browser, page, _ = sign_in(ctx, "soundtrack-mpv", init_script=ADAPTER)
        page.expose_function("nativeCommand", send)
        assert play(page, 4).json()["delivery"] == "worker_stream"
        menu = page.get_by_test_id("mpv-audio-select")
        with page.expect_response(f"**/api/v1/items/{series_tracks['series_id']}/prefs", timeout=10000) as saved:
            menu.select_option("2", timeout=8000)
        assert saved.value.ok and saved.value.json()["audio_language"] == "en"
        wait_until(lambda: menu.input_value() == "2", 5, "mpv selected English")
        page.get_by_test_id("close-player-btn").click()
        browser.close()
    browser, page, _ = sign_in(ctx, "after-mpv")
    assert play(page, 2).json()["delivery"] == "worker_stream"
    check_audio(page, 1, 440)
    page.get_by_test_id("close-player-btn").click()
    browser.close()
    print("[ok] The desktop track selection reached a fresh browser on another episode")


def playback(ctx, episodes):
    first, page, _ = sign_in(ctx, "soundtrack")
    series_tracks = play(page, 1).json()["series_tracks"]
    check_audio(page, 1, 440)
    with page.expect_response(SESSION) as changed:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    assert changed.value.request.post_data_json["audio_stream_index"] == 2
    video = check_audio(page, 2, 880)
    video.evaluate("video => video.currentTime = video.duration - 0.5")
    with page.expect_response(SESSION) as following:
        page.get_by_test_id("up-next-play-now").click(timeout=10000)
    assert following.value.request.post_data_json["item_id"] == episodes[2]
    assert following.value.json()["delivery"] == "worker_hls"
    check_audio(page, 3, 880)
    page.get_by_test_id("close-player-btn").click()
    first.close()

    second, page, _ = sign_in(ctx, "another-device")
    for number, index, tone, delivery in [(3, 1, 440, "worker_stream"), (4, 1, 880, "worker_stream"),
                                          (2, 3, 880, "worker_hls")]:
        assert play(page, number).json()["delivery"] == delivery
        check_audio(page, index, tone)
        page.get_by_test_id("close-player-btn").click()
    second.close()
    check_profile(ctx, episodes, series_tracks)
    check_member(ctx, series_tracks)
    check_desktop(ctx, series_tracks)


if __name__ == "__main__":
    run_media_test(series, prepare, playback)
