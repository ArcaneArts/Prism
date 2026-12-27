"""One song follows another without a pause, and repeat starts over."""

import subprocess
from functools import partial

from run_phase6_web_e2e import audio, go, listen_item, sign_in, wait_until
from run_phase7_audio_e2e import run_media_test

ALBUM = "Unbroken"
SIDE = ["Undertow", "Crosscurrent", "Backwash"]
SECONDS, HZ = 14, 441
PLAYER = "document.querySelector('[data-testid=\"prism-audio-element\"]')"
NEXT = PLAYER.replace("element", "next")

# Everything the page plays, sampled where it leaves for the speakers.
RECORDER = """() => {
    const connect = AudioNode.prototype.connect;
    const contexts = new Set();
    window.heard = [];
    AudioNode.prototype.connect = function (target, ...rest) {
        if (target instanceof AudioDestinationNode && !this.recorder) {
            const recorder = this.recorder = this.context.createScriptProcessor(256, 1, 1);
            const id = contexts.size;
            contexts.add(recorder);
            recorder.onaudioprocess = ({inputBuffer, playbackTime}) => {
                const samples = inputBuffer.getChannelData(0);
                let peak = 0;
                for (const sample of samples) peak = Math.max(peak, Math.abs(sample));
                window.heard.push([id, playbackTime, inputBuffer.duration, peak]);
            };
            connect.call(this, recorder);
            connect.call(recorder, target);
        }
        return connect.call(this, target, ...rest);
    };
}"""


def library(media):
    """A steady tone cut into songs in the middle of a wave, so any pause or overlap is audible."""
    folder = media / "Music" / "Tidal Works" / ALBUM
    folder.mkdir(parents=True)
    for index, title in enumerate(SIDE):
        # FFmpeg 9 otherwise takes the first partial block after -ss as
        # the FLAC block size. WebKit rejects the 72-sample second track.
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", f"sine=frequency={HZ}:sample_rate=44100:duration=60",
            "-ss", str(index * SECONDS), "-t", str(SECONDS), "-c:a", "flac", "-frame_size", "4608",
            "-metadata", f"title={title}", "-metadata", "artist=Tidal Works", "-metadata", f"album={ALBUM}",
            "-metadata", f"track={index + 1}", str(folder / f"{index + 1:02} {title}.flac"),
        ], check=True)


def prepare(api):
    return [wait_until(lambda: listen_item(api, "track", title), 120, title) for title in SIDE]


def until(page, expression, timeout, what):
    wait_until(lambda: page.wait_for_timeout(50) or page.evaluate(f"() => Boolean({expression})"), timeout, what, interval_s=0)


def playing(page, title, after=0.2):
    until(page, f"document.querySelector('[data-testid=\"mini-player-title\"]')?.textContent === {title!r} && "
                f"{PLAYER}.currentTime > {after} && !{PLAYER}.paused", 40, f"{title} to play")


def between_songs(page):
    """The longest silence and the longest overlap in milliseconds, from what reached the speakers."""
    heard = page.evaluate("heard")
    loud = sorted((at, at + length, player) for player, at, length, peak in heard if peak > 0.02)
    assert len(loud) > 100, len(heard)
    end, pause = loud[0][1], 0
    for start, stop, _ in loud:
        pause, end = max(pause, start - end), max(end, stop)
    blocks = [{start for start, _, player in loud if player == each} for each in {player for _, _, player in loud}]
    both = len(set.intersection(*blocks)) if len(blocks) > 1 else 0
    return pause * 1000, both * (loud[0][1] - loud[0][0]) * 1000


def near_the_end(page, title, left=4):
    """Skips to the last seconds of a song and waits until the next one is ready."""
    playing(page, title)
    page.evaluate(f"{PLAYER}.currentTime = {SECONDS - left}")
    # It plays its first moment unheard, then goes back to the start.
    until(page, f"{NEXT}.played.length && {NEXT}.paused && !{NEXT}.muted && {NEXT}.currentTime === 0", 20,
          f"the song after {title} to be ready")


def waits(page, title):
    """The next song is ready but silent, and the bar still shows this one."""
    assert page.evaluate(f"{NEXT}.paused && {NEXT}.currentTime === 0")
    assert page.get_by_test_id("mini-player-title").inner_text() == title


def songs(ctx, _items, *, webkit):
    browser, page, _ = sign_in(ctx, "gapless")
    page.evaluate(RECORDER)
    opened = []
    page.on("response", lambda response: opened.append(response) if response.url.endswith("/playback/session") else None)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    for title in SIDE:
        page.get_by_test_id(f"track-row-{title}").get_by_role("button", name="Add to queue").click()

    # A muted WebKit player passes on only its first four seconds after a start or a seek.
    near_the_end(page, SIDE[0], 3)
    page.evaluate("heard.length = 0")
    playing(page, SIDE[1], 2)
    pause, both = between_songs(page)
    print(f"[gapless] {'WebKit' if webkit else 'Chromium'}: {pause:.0f} ms of silence, {both:.0f} ms of both songs")
    # A busy computer starts players late, and WebKit's clock is coarse. One player alone left 70 ms
    # in Chromium.
    limit = 120 if webkit else 45
    assert pause <= limit and both <= limit, (pause, both)
    assert len(opened) == 2, "Every song opens once"

    # Paused with the next song ready: nothing starts by itself, and Play goes on here.
    near_the_end(page, SIDE[1], 2)
    bar = page.get_by_test_id("mini-player")
    bar.get_by_role("button", name="Pause", exact=True).click()
    page.wait_for_timeout(3000)
    waits(page, SIDE[1])
    # Back to the middle: the next song waits for the real end.
    page.evaluate(f"{PLAYER}.currentTime = 5")
    bar.get_by_role("button", name="Play", exact=True).click()
    page.wait_for_timeout(3000)
    waits(page, SIDE[1])

    # The last song on repeat starts over instead of going quiet.
    near_the_end(page, SIDE[1])
    playing(page, SIDE[2])
    assert len(opened) == 3, len(opened)
    for name in ("Repeat: off", "Repeat: all"):
        bar.get_by_role("button", name=name).click()
    for _ in range(2):
        page.evaluate(f"{PLAYER}.currentTime = {SECONDS - 1.5}")
        until(page, f"{PLAYER}.currentTime > {SECONDS - 1.4}", 10, "the end of the last song")
        until(page, f"{PLAYER}.currentTime > 0.3 && {PLAYER}.currentTime < 3 && !{PLAYER}.paused", 10, "the song to start over")
    assert page.get_by_test_id("mini-player-title").inner_text() == SIDE[2]

    # With the whole queue on repeat, the first song follows the last. Turned off in the last
    # seconds, playback stops there.
    bar.get_by_role("button", name="Repeat: one").click()
    bar.get_by_role("button", name="Repeat: off").click()
    near_the_end(page, SIDE[2])
    playing(page, SIDE[0])
    near_the_end(page, SIDE[0])
    playing(page, SIDE[1])
    near_the_end(page, SIDE[1])
    playing(page, SIDE[2])
    near_the_end(page, SIDE[2])
    for name in ("Repeat: all", "Repeat: one"):
        bar.get_by_role("button", name=name).click()
    until(page, f"{PLAYER}.ended", 10, "the queue to end")
    page.wait_for_timeout(1000)
    assert page.evaluate(f"{NEXT}.paused && !{NEXT}.currentSrc.includes('stream') || {NEXT}.readyState === 0")
    assert page.get_by_test_id("mini-player-title").inner_text() == SIDE[2]
    browser.close()


def short_blocks(media):
    """A valid FLAC whose 72-sample blocks give WebKit a decode error."""
    audio(media / "Music" / "Tidal Works" / ALBUM / "02 Crosscurrent.flac", SECONDS, HZ,
          codec=("-c:a", "flac", "-frame_size", "72"),
          tags={"title": SIDE[1], "artist": "Tidal Works", "album": ALBUM, "track": "2"})


def one_song(api):
    return wait_until(lambda: listen_item(api, "track", SIDE[1]), 120, SIDE[1])["id"]


def rejected_flac(ctx, item_id):
    from run_phase7_native_hls_e2e import decode

    browser, page, _ = sign_in(ctx, "short-blocks")
    page.evaluate("""() => {
        window.decodeErrors = [];
        document.addEventListener("error", event => {
            if (event.target instanceof HTMLAudioElement) window.decodeErrors.push(event.target.error?.code);
        }, true);
    }""")
    opened = []
    page.on("response", lambda response: opened.append(response) if response.url.endswith("/playback/session") else None)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    page.get_by_test_id(f"track-row-{SIDE[1]}").get_by_role("button", name="Add to queue").click()
    page.wait_for_function(f"window.decodeErrors.length || {PLAYER}.currentTime > 0.5")
    if page.evaluate("window.decodeErrors.length"):
        until(page, f"!{PLAYER}.paused && {PLAYER}.currentTime > 0.5", 30,
              "a conversion after WebKit rejected the FLAC")
        assert page.evaluate("window.decodeErrors") == [3]
        assert len(opened) == 2, len(opened)
        first, second = [response.json() for response in opened]
        assert first["delivery"] == "worker_stream" and second["delivery"] == "worker_hls"
        assert opened[1].request.post_data_json["item_id"] == item_id
        assert first["media_file_id"] == second["media_file_id"]
        tone = decode(ctx["base"] + second["native_hls_url"], HZ)
        with page.expect_response(lambda r: r.request.method == "DELETE" and r.url.endswith(second["session_id"])) as stopped:
            page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()
        assert stopped.value.status == 204 and len(opened) == 2
        print(f"[ok] WebKit rejected short FLAC blocks, played {tone} Hz through one conversion and released it")
    else:
        assert len(opened) == 1 and opened[0].json()["delivery"] == "worker_stream"
        print("[ok] This decoder played short FLAC blocks directly")
    browser.close()


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(library, prepare, partial(songs, webkit=webkit), webkit=webkit)
    run_media_test(short_blocks, one_song, rejected_flac, webkit=True)
