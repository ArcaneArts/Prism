"""Choose a lower streaming quality on one device, for films and music apart."""

import re
import subprocess
import sys
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from player_ui import reveal_video_controls
from run_phase6_web_e2e import go, listen_item, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import FILM, VIDEO, run_media_test, sign_in
from run_phase7_native_hls_e2e import decode

SONG = "Heavy Rain"
FILM_BPS, SONG_BPS = 1_500_000, 128_000


def library(media):
    movie(media, duration=16)
    folder = media / "Music" / "Weather" / "Forecast"
    folder.mkdir(parents=True)
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000:duration=16",
        "-f", "lavfi", "-i", "anoisesrc=amplitude=0.004:sample_rate=48000:duration=16", "-filter_complex", "amix=normalize=0",
        "-c:a", "flac", "-metadata", f"title={SONG}", "-metadata", "artist=Weather", "-metadata", "album=Forecast",
        str(folder / f"01 {SONG}.flac"),
    ], check=True)


def prepare(api):
    wait_until(lambda: listen_item(api, "track", SONG), 90, SONG)
    return wait_until(lambda: next((x for x in api("GET", "/api/v1/watch/home")["recent_movies"] if x["title"] == FILM), None), 90, FILM)


def choose(page, tab, bps):
    go(page, "settings", tab)
    page.get_by_test_id(f"settings-quality-{bps}").click()


def play(page, title):
    if title == FILM:
        go(page, "watch", "movies")
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        button, player = page.get_by_test_id("detail-play-btn"), VIDEO
    else:
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        button, player = page.get_by_test_id(f"track-row-{SONG}").get_by_role("button", name=f"Play {SONG}"), "prism-audio-element"
    sessions = []
    page.on("response", lambda response: sessions.append(response) if response.url.endswith("/playback/session") else None)
    button.click()
    page.wait_for_function("""id => {
        const player = document.querySelector(`[data-testid="${id}"]`);
        return player && !player.paused && player.currentTime > 1;
    }""", arg=player, timeout=60_000)
    # Chromium has no H.264 and asks once more.
    assert 1 <= len(sessions) <= 2, len(sessions)
    limits = {session.request.post_data_json["capabilities"].get("max_bitrate_bps") for session in sessions}
    assert len(limits) == 1, limits
    return limits.pop(), sessions[-1].json()


def peak(api, job):
    """The most any variant sends in one segment, in bits per second."""
    prefix = job["stream_url"].rsplit("/", 1)[0]

    def text(name):
        return api("GET", f"{prefix}/{name}", raw=True)[2].decode()

    names = re.findall(r"^\w+\.m3u8$", text(job["stream_url"].rsplit("/", 1)[1]), re.M) or [job["stream_url"].rsplit("/", 1)[1]]
    rates = []
    for name in names:
        playlist = wait_until(lambda: (found := text(name)).count("#EXT-X-ENDLIST") and found, 120, f"{name} to finish")
        for seconds, segment in re.findall(r"#EXTINF:([\d.]+),\n(\S+)", playlist):
            # The last segment can be so short that it is mostly container.
            if float(seconds) >= 1:
                rates.append(len(api("GET", f"{prefix}/{segment}", raw=True)[2]) * 8 / float(seconds))
    assert len(rates) >= 3, rates
    return max(rates)


def exercise(ctx, _film):
    api = ctx["api"]
    browser, page, _ = sign_in(ctx, "quality")
    choose(page, "watch", FILM_BPS)
    choose(page, "listen", SONG_BPS)
    page.reload(wait_until="networkidle")
    for title, tab, bps, tone in [(FILM, "watch", FILM_BPS, 880), (SONG, "listen", SONG_BPS, 880)]:
        go(page, "settings", tab)
        assert page.get_by_test_id(f"settings-quality-{bps}").get_attribute("aria-checked") == "true"
        asked, job = play(page, title)
        assert asked == bps and job["delivery"] == "worker_hls", (asked, job["decision_reason"])
        measured = peak(api, job)
        assert measured <= bps, (title, measured)
        heard = decode(urljoin(api.base, job["native_hls_url"]), tone)
        print(f"[ok] {title}: at most {measured:.0f} bps of {bps}, {heard} Hz")
        if title == FILM:
            reveal_video_controls(page)
            page.get_by_test_id("close-player-btn").click()
        choose(page, tab, "null")
    page.reload(wait_until="networkidle")
    asked, job = play(page, SONG)
    assert asked is None and job["delivery"] == "worker_stream", (asked, job["delivery"])
    print("[ok] Original played the file itself again")
    browser.close()


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(library, prepare, exercise, webkit=webkit)
