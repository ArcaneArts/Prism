"""What a Chromecast plays carries on: the next song or episode, a new link, a new conversion."""

import json
import shutil
import subprocess

from run_phase6_web_e2e import audio, episodes_of, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_mpv_e2e import marker

SHOW = "Lantern Point"
EPISODE_SECONDS = 40
SONGS = [("Ebb", 440, 9), ("Slack Water", 550, 7), ("Flood", 660, 7)]

# Google's sender SDK, and a TV that reads what it was given over HTTP as time passes. Like the real
# SDK, its player goes back to 0:00 before the media says why it stopped.
TV = """(() => {
    const listeners = {}, contextListeners = {};
    const emit = (bag, type, event) => { for (const fn of [...(bag[type] ?? [])]) fn(event ?? {}); };
    const on = bag => (type, fn) => (bag[type] ??= new Set()).add(fn);
    const off = bag => (type, fn) => bag[type]?.delete(fn);
    const player = {isConnected: true, isMediaLoaded: false, isPaused: false, currentTime: 0, duration: 0};
    const tv = window.tv = {loads: [], stops: [], closed: 0, player};
    let session = null, media = null, clock;

    class Media {
        playerState = 'PLAYING'; idleReason = null; updates = new Set();
        constructor(info) { this.media = info; }
        getEstimatedTime() { return player.currentTime; }
        addUpdateListener(fn) { this.updates.add(fn); }
        removeUpdateListener(fn) { this.updates.delete(fn); }
        editTracksInfo(request, done) { done(); }
    }
    const idle = reason => {
        clearInterval(clock);
        if (!media) return;
        const ended = media;
        media = null;
        tv.stops.push({reason, at: player.currentTime});
        Object.assign(player, {isMediaLoaded: false, currentTime: 0, duration: 0});
        emit(listeners, 'currentTimeChanged');
        emit(listeners, 'durationChanged');
        Object.assign(ended, {playerState: 'IDLE', idleReason: reason});
        for (const fn of [...ended.updates]) fn(false);
    };
    const read = async (url, options) => {
        const response = await fetch(url, options);
        if (!response.ok) throw Error(`HTTP ${response.status}`);
        return response;
    };
    // The segment that holds a moment, once the conversion has got there.
    const segments = async url => {
        const text = await (await read(url)).text();
        const variant = text.includes('#EXT-X-STREAM-INF') && text.split('\\n').find(line => line && !line.startsWith('#'));
        if (variant) return segments(new URL(variant, url));
        let at = 0, length = 0;
        const list = [];
        for (const line of text.split('\\n')) {
            if (line.startsWith('#EXTINF:')) length = parseFloat(line.slice(8));
            else if (line && !line.startsWith('#')) { list.push({url: new URL(line, url), from: at, to: at += length}); }
        }
        return list;
    };
    const run = (source, own) => {
        const seen = new Set();
        let busy = false, list = [];
        clock = setInterval(async () => {
            if (busy || player.isPaused || media !== own) return;
            busy = true;
            try {
                if (source.contentType.includes('mpegURL')) {
                    const holds = part => part.from <= player.currentTime && player.currentTime < part.to;
                    if (!list.some(holds)) list = await segments(source.contentId);
                    const part = list.find(holds);
                    if (part && !seen.has(part.url.href)) await (await read(part.url)).arrayBuffer();
                    if (part) seen.add(part.url.href);
                    else if (player.currentTime < player.duration - 1) return;
                } else {
                    await (await read(source.contentId, {headers: {Range: 'bytes=0-15'}})).arrayBuffer();
                }
                if (media !== own || player.isPaused) return;
                player.currentTime = Math.min(player.duration, player.currentTime + 0.25);
                emit(listeners, 'currentTimeChanged');
                if (player.currentTime >= player.duration) idle('FINISHED');
            } catch (error) {
                tv.lastError = String(error);
                if (media === own) idle('ERROR');
            } finally {
                busy = false;
            }
        }, 250);
    };

    const context = {
        setOptions() {},
        async requestSession() {
            session = {
                getReceiverFriendlyName: () => 'Living Room TV',
                async loadMedia(request) {
                    tv.loads.push({url: request.media.contentId, title: request.media.metadata.title, at: request.currentTime});
                    idle('INTERRUPTED');
                    const own = media = new Media(request.media);
                    Object.assign(player, {isMediaLoaded: true, isPaused: false, currentTime: request.currentTime,
                                           duration: request.media.duration});
                    emit(listeners, 'durationChanged');
                    run(request.media, own);
                    if (tv.delayReply) await new Promise(resolve => { tv.reply = resolve; });
                },
                endSession() {
                    session = null;
                    tv.closed++;
                    idle('CANCELLED');
                    emit(contextListeners, 'sessionStateChanged', {sessionState: 'SESSION_ENDED'});
                },
                getMediaSession: () => media, addMessageListener() {}, removeMessageListener() {},
            };
        },
        getCurrentSession: () => session,
        addEventListener: on(contextListeners), removeEventListener: off(contextListeners),
    };
    class Controller {
        playOrPause() {
            player.isPaused = !player.isPaused;
            emit(listeners, 'isPausedChanged');
        }
        seek() { emit(listeners, 'currentTimeChanged'); }
        addEventListener = on(listeners);
        removeEventListener = off(listeners);
    }
    window.chrome = {...window.chrome, cast: {
        AutoJoinPolicy: {ORIGIN_SCOPED: 'origin_scoped'},
        Image: class { constructor(url) { this.url = url; } },
        media: {
            DEFAULT_MEDIA_RECEIVER_APP_ID: 'CC1AD845', GenericMediaMetadata: class {},
            MediaInfo: class { constructor(contentId, contentType) { Object.assign(this, {contentId, contentType}); } },
            LoadRequest: class { constructor(media) { this.media = media; } },
            Track: class { constructor(trackId, type) { Object.assign(this, {trackId, type}); } },
            TrackType: {TEXT: 'TEXT'}, TextTrackType: {SUBTITLES: 'SUBTITLES'},
            EditTracksInfoRequest: class {},
        },
    }};
    window.cast = {framework: {
        CastContext: {getInstance: () => context},
        CastContextEventType: {SESSION_STATE_CHANGED: 'sessionStateChanged'}, SessionState: {SESSION_ENDED: 'SESSION_ENDED'},
        RemotePlayer: class { constructor() { return player; } }, RemotePlayerController: Controller,
        RemotePlayerEventType: {IS_CONNECTED_CHANGED: 'isConnectedChanged', IS_PAUSED_CHANGED: 'isPausedChanged',
                                CURRENT_TIME_CHANGED: 'currentTimeChanged', DURATION_CHANGED: 'durationChanged'},
    }};
})()"""


def library(media):
    for number in (1, 2, 3):
        path = media / "TV" / f"{SHOW} {{tmdb-9700}}" / "Season 01" / f"{SHOW} - S01E{number:02}.mkv"
        path.parent.mkdir(parents=True, exist_ok=True)
        # No Chromecast plays MPEG-4 Part 2, so the worker converts it.
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
                        f"testsrc2=size=320x180:rate=24:duration={EPISODE_SECONDS}", "-f", "lavfi", "-i",
                        f"sine=frequency={300 + number * 100}:duration={EPISODE_SECONDS}", "-c:v", "mpeg4", "-g", "24",
                        "-c:a", "aac", str(path)], check=True)
    for number, (title, frequency, seconds) in enumerate(SONGS, 1):
        audio(media / "Music" / "Blue Shoal" / "Tides" / f"{number:02} {title}.mp3", seconds, frequency,
              tags={"artist": "Blue Shoal", "album": "Tides", "title": title, "track": str(number)})


def prepare(api):
    for title, _, _ in SONGS:
        wait_until(lambda: listen_item(api, "track", title), 60, title)
    episodes = wait_until(lambda: (lambda found: len(found) == 3 and found)(episodes_of(api, SHOW)), 60, "episodes")
    return sorted(episodes, key=lambda episode: episode["episode_number"])


def tv(page, expression="tv"):
    # Leaves out the page's own objects, which can't be copied.
    return json.loads(page.evaluate(f"() => JSON.stringify({expression})"))


def until(page, expression, timeout, what):
    wait_until(lambda: page.wait_for_timeout(100) or page.evaluate(f"() => Boolean({expression})"), timeout, what, interval_s=0)


def silent_here(page, element):
    """Counts how often the player on this device starts while the TV plays."""
    page.get_by_test_id(element).evaluate(
        "media => { window.playedHere = 0; media.addEventListener('playing', () => { window.playedHere++; }); }")


def album(ctx):
    browser, page, _ = sign_in(ctx, "cast-album", init_script=TV)
    try:
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        for title, _, _ in SONGS:
            page.get_by_test_id(f"track-row-{title}").get_by_role("button", name="Add to queue").click()
        page.wait_for_function("document.querySelector('[data-testid=\"prism-audio-element\"]').currentTime > 0.3")
        page.get_by_test_id("mini-player-expand").click()
        page.get_by_test_id("chromecast-btn").click()
        until(page, "tv.loads.length === 1 && tv.player.currentTime > 1", 20, "the first song on the TV")
        silent_here(page, "prism-audio-element")
        until(page, "tv.loads.length === 2 && tv.player.currentTime > 1", 30, "the second song on the TV")
        page.get_by_test_id("cast-play-pause-btn").click()
        until(page, "tv.player.isPaused", 5, "the TV to pause")
        page.get_by_test_id("cast-play-pause-btn").click()
        until(page, "!tv.player.isPaused", 5, "the TV to go on")
        page.keyboard.press("Escape")
        page.get_by_test_id("mini-player-toggle").click()
        until(page, "tv.player.isPaused", 5, "the mini player to pause the TV")
        at = tv(page, "tv.player.currentTime")
        shown = page.get_by_test_id("mini-player").get_by_role("slider").get_attribute("aria-valuenow")
        assert shown and abs(float(shown) - at * (1000 if float(shown) > 100 else 1)) < 1500, (shown, at)
        page.get_by_test_id("mini-player").get_by_role("button", name="Next", exact=True).click()
        until(page, "tv.loads.length === 3 && tv.player.currentTime > 1", 20, "Next on the TV")
        until(page, "tv.closed === 1", 30, "the TV to close after the last song")
        played = tv(page, "{loads: tv.loads, stops: tv.stops, here: playedHere}")
        assert [load["title"] for load in played["loads"]] == [title for title, _, _ in SONGS], played["loads"]
        assert all(load["at"] == 0 for load in played["loads"][1:]) and played["loads"][0]["at"] < 5, played["loads"]
        assert [stop["reason"] for stop in played["stops"]] == ["FINISHED", "INTERRUPTED", "FINISHED"], played["stops"]
        assert played["here"] == 0, played
        page.get_by_test_id("mini-player").wait_for()
        print("[ok] An album played on the TV song by song, with Next and Pause from the mini player, and closed at its end")
    finally:
        browser.close()


def expire_cast_links(ctx):
    """What four hours do to a link the TV still reads."""
    pid = (ctx["worker_log"].parent / "worker" / "pgdata" / "postmaster.pid").read_text().splitlines()
    subprocess.run([shutil.which("psql"), "-X", "-q", "-h", "127.0.0.1", "-p", pid[3], "-U", "prism", "-d", "prism",
                    "-v", "ON_ERROR_STOP=1", "-c", "UPDATE cast_links SET expires_at = NOW()"], check=True)


def progress(ctx, item):
    return ctx["api"]("GET", f"/api/v1/items/{item['id']}")["summary"].get("progress") or {}


def delay_local_playlist(page):
    """Let the TV get ahead of the browser, then deliver the browser's first playable frames."""
    held = []
    page.route("**/transcode/**/index.m3u8*", lambda route: held.append(route), times=1)

    def release():
        video = page.get_by_test_id("prism-video-element")
        silent_here(page, "prism-video-element")
        wait_until(lambda: page.wait_for_timeout(50) or held, 10, "the local playlist", interval_s=0)
        held[0].continue_()
        wait_until(lambda: video.evaluate("v => v.readyState >= v.HAVE_FUTURE_DATA"), 30, "local video to be playable")
        assert video.evaluate("v => v.paused") and tv(page, "playedHere") == 0
        return video

    return release


def show(ctx, episodes):
    api = ctx["api"]
    marker(api, episodes[1]["id"], "credits", 12_000, 39_000)
    settings = "/api/v1/admin/settings/transcode"
    api("PUT", settings, {**api("GET", settings), "max_concurrent_transcodes": 4, "idle_timeout_minutes": 1})
    scratch = ctx["worker_log"].parent / "worker" / "transcode"
    browser, page, _ = sign_in(ctx, "cast-show", init_script=TV)
    try:
        go(page, "watch", "shows")
        page.get_by_test_id(f"media-card-{SHOW}").first.click(position={"x": 20, "y": 20})
        # The receiver can already be playing while the sender still awaits LOAD.
        release = delay_local_playlist(page)
        page.evaluate("tv.delayReply = true")
        page.get_by_test_id("play-episode-S01E01").click()
        page.get_by_test_id("chromecast-btn").click()
        until(page, "tv.loads.length === 1 && tv.player.currentTime > 2", 40, "the first episode on the TV")
        video = release()
        assert not video.evaluate("v => v.controls")
        assert page.get_by_test_id("video-controls").count() == 0
        video.press("Space")
        page.evaluate("() => { tv.delayReply = false; tv.reply(); }")
        page.get_by_test_id("cast-active-bar").wait_for()
        assert video.evaluate("v => v.paused") and tv(page, "playedHere") == 0

        # The link runs out, and the worker is away when the app asks for another.
        refused = []
        page.route("**/api/v1/cast/links", lambda route: refused.append(1) or route.abort(), times=2)
        expire_cast_links(ctx)
        until(page, "tv.stops.length === 1", 30, "the TV to lose its stream")
        lost = tv(page, "tv.stops[0]")
        until(page, f"tv.loads.length === 2 && tv.player.currentTime > {lost['at'] + 1}", 30, "the TV to go on")
        again = tv(page, "tv.loads[1]")
        assert lost["reason"] == "ERROR" and len(refused) == 2 and abs(again["at"] - lost["at"]) < 0.5, (lost, again, refused)
        assert again["url"] != tv(page, "tv.loads[0].url")
        print(f"[ok] The TV went on at {again['at']:.1f} s with a new link after two failed attempts")

        # Paused until the worker clears the conversion.
        jobs = [path for path in scratch.iterdir() if path.is_dir()]
        page.get_by_test_id("cast-play-pause-btn").click()
        until(page, "tv.player.isPaused", 5, "the TV to pause")
        paused = tv(page, "tv.player.currentTime")
        wait_until(lambda: page.wait_for_timeout(500) or not any(path.exists() for path in jobs), 200,
                   "the paused conversion to expire", interval_s=0)
        assert abs(progress(ctx, episodes[0])["position_ms"] - paused * 1000) < 400
        page.evaluate("() => { tv.player.currentTime += 12; }")  # Past what the TV has read.
        page.get_by_test_id("cast-play-pause-btn").click()
        until(page, "tv.loads.length === 3", 40, "a new conversion")
        resumed = tv(page, "tv.loads[2]")
        assert abs(resumed["at"] - paused - 12) < 1.5, (paused, resumed)
        until(page, f"tv.player.currentTime > {resumed['at'] + 1}", 40, "the new conversion on the TV")
        assert tv(page, "playedHere") == 0
        print(f"[ok] A film paused on the TV for over a minute went on at {resumed['at']:.1f} s in a new conversion")

        # The TV can start the next episode before the local player has its playlist.
        release = delay_local_playlist(page)
        page.evaluate(f"() => {{ tv.player.currentTime = {EPISODE_SECONDS - 3}; }}")
        until(page, "tv.loads.length === 4 && tv.player.currentTime > 1", 60, "the next episode on the TV")
        page.get_by_test_id("cast-active-bar").wait_for()
        wait_until(lambda: progress(ctx, episodes[0]).get("completed"), 10, "the first episode to be finished")
        following = tv(page, "tv.loads[3]")
        assert following["at"] == 0 and following["title"] == episodes[1]["title"], following
        video = release()
        page.get_by_test_id("cast-disconnect-btn").click()
        page.get_by_test_id("cast-active-bar").wait_for(state="detached")
        assert tv(page, "tv.closed") == 1
        stopped = tv(page, "tv.stops.at(-1).at")
        wait_until(lambda: video.evaluate("v => !v.seeking && v.readyState >= v.HAVE_FUTURE_DATA"), 10,
                   "the local player to finish seeking")
        assert abs(video.evaluate("v => v.currentTime") - stopped) < 0.4
        assert video.evaluate("v => v.paused") and tv(page, "playedHere") == 0
        page.get_by_test_id("video-play-toggle").click()
        wait_until(lambda: video.evaluate("v => v.currentTime") > stopped + 0.5, 10, "Play after casting")
        print(f"[ok] The next episode played only on the TV. Stop left the browser paused at {stopped:.2f} s until Play")

        # An old credits countdown must not change the episode after rewinding on the TV.
        video.evaluate("v => { v.pause(); v.currentTime = 14; }")
        page.get_by_test_id("up-next-overlay").wait_for()
        page.get_by_test_id("chromecast-btn").click()
        until(page, "tv.loads.length === 5 && tv.player.currentTime > 14", 40, "the credits on the TV")
        page.get_by_test_id("cast-active-bar").wait_for()
        page.evaluate("tv.player.currentTime = 4")
        until(page, "tv.player.currentTime > 4 && tv.player.currentTime < 10", 10, "rewind on the TV")
        page.get_by_test_id("cast-disconnect-btn").click()
        page.get_by_test_id("cast-active-bar").wait_for(state="detached")
        wait_until(lambda: video.evaluate("v => v.paused && !v.seeking && v.currentTime < 10"), 10, "rewound position")
        assert page.get_by_test_id("up-next-overlay").count() == 0

        # Stop while the TV is playing episode three but its LOAD reply is still in flight.
        page.get_by_test_id("chromecast-btn").click()
        page.get_by_test_id("cast-active-bar").wait_for()
        page.evaluate(f"() => {{ tv.delayReply = true; tv.player.currentTime = {EPISODE_SECONDS - 3}; }}")
        until(page, "tv.loads.length === 7 && tv.player.currentTime > 2", 60, "episode three on the TV")
        wait_until(lambda: video.evaluate("v => v.readyState >= v.HAVE_FUTURE_DATA"), 30, "episode three locally")
        page.get_by_test_id("cast-disconnect-btn").click()
        stopped = tv(page, "tv.stops.at(-1).at")
        page.evaluate("tv.reply()")
        page.get_by_test_id("cast-active-bar").wait_for(state="detached")
        wait_until(lambda: video.evaluate("v => v.paused && !v.seeking"), 10, "paused handback")
        assert abs(video.evaluate("v => v.currentTime") - stopped) < 0.4
        wait_until(lambda: abs(progress(ctx, episodes[2]).get("position_ms", 0) - stopped * 1000) < 400,
                   10, "the TV position saved during LOAD")
        page.get_by_test_id("close-player-btn").click()
        print(f"[ok] Rewind cleared Up Next. Stop before the TV replied saved episode three at {stopped:.2f} s")
    finally:
        browser.close()


def exercise(ctx, episodes):
    album(ctx)
    show(ctx, episodes)


if __name__ == "__main__":
    run_media_test(library, prepare, exercise)
