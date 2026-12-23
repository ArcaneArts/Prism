"""Remember a show's soundtrack and subtitles across Up Next, file layouts and devices."""

import subprocess
import tempfile
from pathlib import Path

from run_phase6_web_e2e import ADMIN_PASSWORD, episodes_of, go, sign_in, wait_until
from run_phase7_audio_e2e import (
    VIDEO, add_subtitles, attach_meter, choose_captions, expect_captions, hear, make_movie, run_media_test,
)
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
        source = add_subtitles(make_movie(Path(temp)))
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
            if number == 4:
                french = clip.with_suffix(".fr.vtt")
                clip.with_suffix(".de.vtt").write_text(french.read_text().replace("Français", "Deutsch"))
                french.unlink()
            (season / f"{stem}.nfo").write_text(
                f"<episodedetails><title>Flight {number}</title><season>1</season><episode>{number}</episode>"
                "<tmdbid>77709</tmdbid></episodedetails>")
        stem = f"{SHOW} - S01E05 - Embedded"
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-i", str(source),
            "-i", str(source.with_suffix(".en.default.srt")), "-i", str(source.with_suffix(".fr.vtt")),
            # The second audio track is file stream 3 but mpv audio ID 2.
            "-map", "0:v", "-map", "0:a:0", "-map", "1:s", "-map", "0:a:1", "-map", "2:s",
            "-c", "copy", "-c:s", "srt", "-t", "24",
            "-metadata:s:s:0", "language=eng", "-metadata:s:s:1", "language=fra",
            "-disposition:s:0", "default", "-disposition:s:1", "0", str(season / f"{stem}.mkv"),
        ], check=True)
        (season / f"{stem}.nfo").write_text(
            "<episodedetails><title>Embedded</title><season>1</season><episode>5</episode>"
            "<tmdbid>77709</tmdbid></episodedetails>")


def prepare(api):
    episodes = wait_until(lambda: (lambda items: items if len(items) == 5 else None)(episodes_of(api, SHOW)),
                          45, "five episodes")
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


def play_next(page, episode_id):
    # A seek beyond the generated playlist can open another session for the current
    # episode before the countdown appears. Check the first request from Play now.
    button = page.get_by_test_id("up-next-play-now")
    button.wait_for(state="visible", timeout=10000)
    assert page.get_by_test_id("up-next-overlay").get_attribute("data-next-id") == episode_id
    with page.expect_request(SESSION) as following:
        button.click()
    request = following.value
    assert request.post_data_json["item_id"] == episode_id
    assert not request.post_data_json["start_position_ms"]
    response = request.response()
    assert response and response.ok
    return response.json()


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
        for key in ("audio_language", "subtitle_language"):
            body = {"expected_profile_key": main, key: tag}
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
    assert api("PUT", prefs, {"expected_profile_key": main, "subtitle_language": "off"},
               token=token, raw=True)[0] == 409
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
    body = {"expected_profile_key": member["id"], "audio_language": "en", "subtitle_language": "fr_CA"}
    saved = api("PUT", prefs, body, token=token)
    assert saved["audio_language"] == "en" and saved["subtitle_language"] == "fr"
    api("PUT", grants, {"permissions": []})
    assert api("GET", prefs, token=token, raw=True)[0] == 403
    assert api("PUT", prefs, body, token=token, raw=True)[0] == 403
    assert api("GET", prefs)["audio_language"] == "fr"
    assert not api("GET", prefs).get("subtitle_language")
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


def check_subtitles(ctx, episodes):
    browser, page, _ = sign_in(ctx, "series-captions")
    opened = play(page, 1).json()
    series_id = opened["series_tracks"]["series_id"]
    prefs = f"/api/v1/items/{series_id}/prefs"
    video = check_audio(page, 1, 440)
    video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
    expect_captions(video, "en", "English: Red", 7, 8)
    assert not ctx["api"]("GET", prefs).get("subtitle_language")
    choose_captions(video, "fr")
    expect_captions(video, "fr", "Français: Red", 7, 8)
    video.evaluate("video => { video.currentTime = video.duration - 0.5; return video.play(); }")
    play_next(page, episodes[2])
    video = check_audio(page, 1, 440)
    video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
    expect_captions(video, "fr", "Français: Red", 7, 8)
    assert ctx["api"]("GET", prefs)["subtitle_language"] == "fr"
    page.get_by_test_id("close-player-btn").click()

    # Episode 4 has no French subtitles. Playing its default must not change the series.
    play(page, 4)
    video = page.get_by_test_id(VIDEO)
    video.evaluate("async video => { await video.play(); video.pause(); video.currentTime = 7.33; }")
    expect_captions(video, "en", "English: Red", 7, 8)
    page.get_by_test_id("close-player-btn").click()
    assert ctx["api"]("GET", prefs)["subtitle_language"] == "fr"
    browser.close()

    with native_engine(ctx["base"]) as send:
        desktop, page, _ = sign_in(ctx, "series-captions-mpv", init_script=ADAPTER)
        page.expose_function("nativeCommand", send)
        play(page, 3)
        menu = page.get_by_test_id("mpv-subtitle-select")
        wait_until(lambda: menu.locator("option:checked").inner_text(timeout=1000).startswith("French"),
                   10, "mpv restored French from another episode")
        page.get_by_test_id("close-player-btn").click()
        assert play(page, 5).json()["delivery"] == "worker_stream"

        def embedded_french():
            chosen = menu.locator("option:checked").inner_text(timeout=1000)
            assert chosen.split(" · ")[0] in ("FR", "FRA", "FRE"), chosen
            return True

        wait_until(embedded_french, 6, "French inside the media file")
        with page.expect_response(ctx["base"] + prefs, timeout=6000) as saved:
            menu.select_option("off")
        assert saved.value.ok and saved.value.json()["subtitle_language"] == "off"
        page.get_by_test_id("close-player-btn").click()
        desktop.close()

    second, page, _ = sign_in(ctx, "series-subs-off")
    play(page, 1)
    video = check_audio(page, 1, 440)
    video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
    expect_captions(video, None, None)
    with page.expect_response(ctx["base"] + prefs, timeout=5000) as saved:
        choose_captions(video, "en")
    assert saved.value.ok and saved.value.json()["subtitle_language"] == "en"
    expect_captions(video, "en", "English: Red", 7, 8)
    with page.expect_response(ctx["base"] + prefs, timeout=5000) as saved:
        choose_captions(video, None)
    assert saved.value.ok and saved.value.json()["subtitle_language"] == "off"
    expect_captions(video, None, None)
    page.get_by_test_id("close-player-btn").click()
    second.close()
    with native_engine(ctx["base"]) as send:
        desktop, page, _ = sign_in(ctx, "series-off-mpv", init_script=ADAPTER)
        page.expose_function("nativeCommand", send)
        play(page, 5)
        stage = page.get_by_test_id("mpv-stage")
        wait_until(lambda: int(stage.get_attribute("data-position-ms", timeout=1000)) > 300, 10, "mpv advancing")
        menu = page.get_by_test_id("mpv-subtitle-select")
        assert menu.locator("option").count() == 3 and menu.input_value() == "off"
        page.get_by_test_id("close-player-btn").click()
        desktop.close()
    print("[ok] Up Next and mpv restored French. Off overrode the next episode's English default.")


def check_combined_tracks(ctx, episodes):
    def check_mkv(page):
        opened = play(page, 5).json()
        assert opened["series_tracks"]["audio_stream_index"] == 3
        assert opened["delivery"] == "worker_stream", (opened["delivery"], opened["decision_reason"])
        stage = page.get_by_test_id("mpv-stage")
        audio = page.get_by_test_id("mpv-audio-select")
        subs = page.get_by_test_id("mpv-subtitle-select")
        initial = int(stage.get_attribute("data-position-ms", timeout=8000))
        wait_until(lambda: int(stage.get_attribute("data-position-ms", timeout=1000)) > initial + 500,
                   10, "direct native playback")
        assert audio.input_value() == "2" and subs.input_value() == "2"
        assert subs.locator("option:checked").inner_text().split(" · ")[0] in ("FR", "FRA", "FRE")
        page.get_by_test_id("close-player-btn").click()

    with native_engine(ctx["base"]) as send:
        desktop, page, _ = sign_in(ctx, "combined-tracks", init_script=ADAPTER)
        page.expose_function("nativeCommand", send)
        opened = play(page, 1).json()
        prefs = f"**/api/v1/items/{opened['series_tracks']['series_id']}/prefs"
        audio = page.get_by_test_id("mpv-audio-select")
        subs = page.get_by_test_id("mpv-subtitle-select")
        with page.expect_response(prefs, timeout=10000) as saved:
            audio.select_option("2", timeout=8000)
        assert saved.value.json()["audio_language"] == "fr"
        french = subs.locator("option", has_text="French")
        with page.expect_response(prefs, timeout=10000) as saved:
            subs.select_option(french.get_attribute("value", timeout=5000))
        assert saved.value.json()["subtitle_language"] == "fr"
        page.get_by_test_id("close-player-btn").click()
        check_mkv(page)
        desktop.close()

    # A fresh native instance cannot inherit aid or sid from the first episode.
    with native_engine(ctx["base"]) as send:
        desktop, page, _ = sign_in(ctx, "combined-fresh", init_script=ADAPTER)
        page.expose_function("nativeCommand", send)
        check_mkv(page)
        desktop.close()
    print("[ok] Direct MKV kept embedded French subtitles and mapped audio stream 3 to mpv ID 2")

    with native_engine(ctx["base"]) as send:
        desktop, page, _ = sign_in(ctx, "combined-fallback", init_script=ADAPTER)

        def missing_stream(command):
            if command["command"] == "mpv_load":
                assert command["mode"]["select_audio"]["index"] == 3
                command["mode"]["select_audio"]["index"] = 99
            return send(command)

        page.expose_function("nativeCommand", missing_stream)
        sessions = []
        page.on("response", lambda r: sessions.append(r) if r.url.endswith("/api/v1/playback/session") else None)
        assert play(page, 2).json()["delivery"] == "worker_stream"
        page.get_by_test_id("mpv-fallback-error").wait_for(timeout=10000)
        page.wait_for_function("document.querySelector('video')?.currentTime > 0.25", timeout=10000)
        assert len(sessions) == 2 and sessions[1].request.post_data_json["item_id"] == episodes[2]
        assert sessions[1].request.post_data_json["audio_stream_index"] == 3
        assert sessions[1].json()["delivery"] == "worker_hls"
        video = check_audio(page, 3, 880)
        video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
        expect_captions(video, "fr", "Français: Red", 7, 8)
        page.get_by_test_id("close-player-btn").click()
        desktop.close()
    print("[ok] Missing native stream fell back once with French audio and captions")


def playback(ctx, episodes):
    first, page, _ = sign_in(ctx, "soundtrack")
    series_tracks = play(page, 1).json()["series_tracks"]
    check_audio(page, 1, 440)
    with page.expect_response(SESSION) as changed:
        page.get_by_role("combobox", name="Audio track", exact=True).select_option("2")
    assert changed.value.request.post_data_json["audio_stream_index"] == 2
    video = check_audio(page, 2, 880)
    video.evaluate("video => video.currentTime = video.duration - 0.5")
    assert play_next(page, episodes[2])["delivery"] == "worker_hls"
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
    check_subtitles(ctx, episodes)
    check_combined_tracks(ctx, episodes)


if __name__ == "__main__":
    run_media_test(series, prepare, playback)
