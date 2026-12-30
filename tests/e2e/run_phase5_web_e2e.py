#!/usr/bin/env python3
"""Headless Playwright E2E for Prism Phase 5.

One live prism-worker (embedded web UI, temp data dir, every online catalog pointed nowhere),
Docker MinIO behind an encrypted S3 source, and headless Chromium. Each section is a function;
`PRISM_P5_ONLY=cast_receiver` runs a subset while iterating, and `PRISM_P5_SHOTS=<dir>` saves
screenshots for review.

  * cast_receiver: an admin sets a Cast receiver app ID in Settings. A sender (Google's sender SDK
    replaced by a mock) casts an encrypted S3 movie; it launches that app ID and asks for a direct
    link. The worker's own `/cast-receiver/` page runs in a second browser (the "TV") on a fake
    CAF framework shim: it plays the file straight from MinIO, decrypting PrismCrypt in the
    receiver tab, while the dashboard's traffic counter for the library doesn't move (0 worker media
    bytes). Its status reaches the sender's cast bar. A forced playback error falls back to the
    worker stream (and the counter moves, which shows it counts). Stopping revokes the link.
    Clearing the app ID goes back to the Default Media Receiver with no direct delivery.
  * airplay: Listen plays an encrypted S3 album (decrypted to blob: URLs). WebKit's AirPlay picker
    and wireless target are mocked. Turning AirPlay on swaps the track for a signed worker URL at the
    same position; collapsing the Now Playing sheet keeps it; the next track gets its own link and
    the old one is revoked; turning AirPlay off goes back to a local blob: at the same position and
    revokes the link. The Media Session carries the title, artist, album and artwork, and its
    next-track button drives Listen.
  * mpv_sidecars: `.srt` / `.vtt` files next to a local movie become its subtitle tracks. With
    the mpv engine (bridge mocked, as in Phase 4), mpv is handed them as token URLs that serve
    WebVTT; a sidecar error shows on the stage without stopping playback. HTML5 gets the same
    tracks as <track> elements.
  * ux_fixes: the Cycle 0 audit's defects, checked in the UI. At phone width a dialog is a
    borderless bottom flyout with a grabber; a swipe down or a backdrop tap closes it, it sits
    above the on-screen keyboard, and a long form (Add user) ignores both and closes only from
    Cancel, X or Escape. A long book title wraps to two lines on the phone's Read cards. On the
    phone's Now Playing, Cast shares the row with Sleep and the selects have no fill of their
    own. The dashboard's Now playing shows a book with a book icon and how far in it is, not
    `0:00`; "Time played" has a unit, and an empty chart says so instead of drawing a scale.
  * search_and_trickplay: `/` opens global search across Watch, Listen and Read with keyboard
    navigation (`ArrowDown`, `Enter`) and tab scopes; playing the local movie shows trickplay
    WebVTT sprite thumbnails on seek-bar hover and seeks on click.
  * up_next_and_audiobook_prefs: playing S01E01 shows the Up Next countdown overlay on credits/end
    with Cancel and Play now transitioning to S01E02; two audiobooks store independent playback
    speed and skip-silence preferences persisted on the worker.
  * offline_sync: a phone's offline device gets a playlist rule over encrypted S3 tracks, and the
    app's companion session. PrismNativeCore's sync engine (what BGTaskScheduler runs) syncs it:
    a first run is cut off mid-file, the next resumes the ranged MinIO download, decrypts to the
    uploaded bytes and reports holdings. Both car players read a remote track and a vault copy without
    sending media through the worker. Android starts with no download folders and repeats sync
    without downloading again. Both phones repair missing and truncated copies. Pausing each
    rule clears the corresponding vault and report.
  * s3_fallback: Watch and Listen play directly, then recover from CORS errors and stalls via
    authorized worker ranges. Denial, corruption and closing the player don't start another stream.
  * s3_ranges: Play and seek large encrypted files without downloading the whole object.

Google's Cast SDKs are never loaded: the sender mock is an init script and the receiver's
gstatic script URL is routed to the shim.
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request
from contextlib import contextmanager
from pathlib import Path
from urllib.parse import urlsplit

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from playwright.sync_api import sync_playwright  # noqa: E402

from android_live import run_android_live  # noqa: E402
from player_ui import reveal_video_controls  # noqa: E402
from run_phase2_web_e2e import pick_free_port, plain_start, sigv4_put_bucket_and_cors, start_minio, stop_minio, stored_file_keys  # noqa: E402
from run_phase3_web_e2e import make_epub  # noqa: E402
from run_phase4_web_e2e import MPV_BRIDGE_SCRIPT, Api, go, unauthed_get, wait_until  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
ADMIN_PASSWORD = "prism-p5-pass-123"
BUCKET = "prism-p5-e2e-bucket"
CAF_RECEIVER_URL = "https://www.gstatic.com/cast/sdk/libs/caf_receiver/v3/cast_receiver_framework.js"
APP_ID = "1A2B3C4D"
ENC_TITLE = "Aurora Run"


ALBUM = ("Apogee", "Solar Winds", ["Orbiting Home", "Second Light"])
LONG_BOOK = "The Lighthouse Keeper and the Unfinished Almanac"


def make_media(media_dir: Path, upload_dir: Path):
    """A local VP9/Opus WebM (so the library has a local source) and an encrypted-upload WebM.

    Playwright's Chromium has no H.264, so the receiver plays VP9/Opus.
    """
    def webm(path: Path, seconds: int, freq: int):
        path.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run([
            "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", f"testsrc=duration={seconds}:size=320x180:rate=24",
            "-f", "lavfi", "-i", f"sine=frequency={freq}:duration={seconds}",
            "-c:v", "libvpx-vp9", "-b:v", "200k", "-deadline", "realtime", "-cpu-used", "8",
            "-c:a", "libopus", "-b:a", "48k", str(path),
        ], check=True)

    comet = media_dir / "Movies" / "Comet Trail (2024)"
    webm(comet / "Comet Trail (2024) {tmdb-77703}.webm", 8, 330)
    # Sidecar subtitles next to it: the scanner files them as the movie's tracks.
    (comet / "Comet Trail (2024) {tmdb-77703}.en.srt").write_text(
        "1\n00:00:00,500 --> 00:00:04,000\nThe comet is early.\n")
    (comet / "Comet Trail (2024) {tmdb-77703}.fr.forced.vtt").write_text(
        "WEBVTT\n\n00:00.500 --> 00:04.000\nLa comète est en avance.\n")
    # A long title, for the two-line card captions on phones.
    make_epub(media_dir / "Books" / f"{LONG_BOOK}.epub", LONG_BOOK, None, [("One", "The lamp is lit.")])
    # Two TV episodes for Up Next countdown verification (with NFO sidecars so offline identification is immediate).
    show_root = media_dir / "TV" / "Starbound (2024) {tmdb-77709}"
    show_dir = show_root / "Season 01"
    show_dir.mkdir(parents=True, exist_ok=True)
    (show_root / "tvshow.nfo").write_text("<tvshow><title>Starbound</title><tmdbid>77709</tmdbid></tvshow>")
    webm(show_dir / "Starbound - S01E01 - Pilot.webm", 4, 380)
    (show_dir / "Starbound - S01E01 - Pilot.nfo").write_text(
        "<episodedetails><title>Pilot</title><season>1</season><episode>1</episode><tmdbid>77709</tmdbid></episodedetails>")
    webm(show_dir / "Starbound - S01E02 - Orbit.webm", 4, 460)
    (show_dir / "Starbound - S01E02 - Orbit.nfo").write_text(
        "<episodedetails><title>Orbit</title><season>1</season><episode>2</episode><tmdbid>77709</tmdbid></episodedetails>")
    # Two audiobooks for per-book playback speed and skip-silence persistence.
    for author, book_title, freq in [("Frank Herbert", "Dune", 320), ("William Gibson", "Neuromancer", 480)]:
        ab_dir = media_dir / "Audiobooks" / author / book_title
        ab_dir.mkdir(parents=True, exist_ok=True)
        subprocess.run([
            "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", f"sine=frequency={freq}:duration=8",
            "-c:a", "libmp3lame", "-b:a", "64k",
            "-metadata", f"title={book_title}", "-metadata", f"artist={author}",
            "-metadata", f"album={book_title}", "-metadata", "genre=Audiobook",
            str(ab_dir / f"01 - {book_title}.mp3"),
        ], check=True)
    upload = upload_dir / f"{ENC_TITLE} (2024) {{tmdb-77704}}.webm"
    webm(upload, 20, 440)

    album, artist, titles = ALBUM
    tracks = []
    for n, title in enumerate(titles, 1):
        out = upload_dir / f"{n:02d} - {title}.mp3"
        subprocess.run([
            "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", f"sine=frequency={400 + 120 * n}:duration=30",
            "-c:a", "libmp3lame", "-b:a", "96k",
            "-metadata", f"title={title}", "-metadata", f"artist={artist}",
            "-metadata", f"album={album}", "-metadata", f"track={n}", "-metadata", "date=2024",
            str(out),
        ], check=True)
        tracks.append(out)
    return upload, tracks


def shot(ctx, page, name, reveal=None, phone=True):
    """Light and dark screenshots at desktop (and phone) width when PRISM_P5_SHOTS is set."""
    out = os.environ.get("PRISM_P5_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    size = page.viewport_size
    devices = [("desktop", size)] + ([("phone", {"width": 390, "height": 844})] if phone else [])
    for device, viewport in devices:
        page.set_viewport_size(viewport)
        # (Some views change layout at phone width; Now Playing goes full screen.)
        page.wait_for_timeout(300)
        if reveal is not None:
            reveal.scroll_into_view_if_needed()
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(400)
            page.screenshot(path=str(Path(out) / f"p5-{device}-{name}-{scheme}.png"))
    page.set_viewport_size(size)
    page.emulate_media(color_scheme="light")
    page.wait_for_timeout(300)


def make_long_movie(media_dir):
    folder = media_dir / "Movies" / "Chromatic Voyage (2024)"
    folder.mkdir(parents=True)
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error",
        "-f", "lavfi", "-i", "color=red:size=96x54:rate=1:duration=2400",
        "-f", "lavfi", "-i", "color=lime:size=96x54:rate=1:duration=2400",
        "-f", "lavfi", "-i", "color=blue:size=96x54:rate=1:duration=2400",
        "-filter_complex", "concat=n=3:v=1:a=0", "-c:v", "libvpx-vp9", "-g", "10",
        "-deadline", "realtime", "-cpu-used", "8", "-threads", "1",
        str(folder / "Chromatic Voyage (2024) {tmdb-77712}.webm"),
    ], check=True)


def movie_by_title(api, title):
    return next((m for m in api("GET", "/api/v1/watch/movies")["items"] if m["title"] == title), None)


def library_bytes(api, library_id) -> int:
    summary = api("GET", "/api/v1/admin/dashboard?range=24h")
    return sum(s["bytes"] for s in summary["traffic_by_library"] if s["id"] == library_id)


# ---- Cast receiver -----------------------------------------------------------------------------

# Google's Cast Web Sender SDK, mocked: records setOptions and LOAD requests, and lets the test
# deliver custom-namespace messages from the receiver to the sender.
SENDER_MOCK_SCRIPT = r"""
(() => {
  const state = {
    options: [], session: null, loaded: [], player: null, listeners: {}, ctxListeners: {},
    messageListeners: {}, activeTracks: null,
  };
  window.__CAST_MOCK__ = state;
  const emit = (bag, type, ev) => { for (const fn of (bag[type] || [])) fn(ev || {}); };

  class RemotePlayer {
    constructor() { this.isConnected = this.isMediaLoaded = true; this.isPaused = false; this.currentTime = 0; this.duration = 20; state.player = this; }
  }
  class RemotePlayerController {
    constructor(player) { this.player = player; }
    playOrPause() { this.player.isPaused = !this.player.isPaused; emit(state.listeners, 'isPausedChanged'); }
    seek() { emit(state.listeners, 'currentTimeChanged'); }
    addEventListener(t, fn) { (state.listeners[t] = state.listeners[t] || []).push(fn); }
    removeEventListener(t, fn) { state.listeners[t] = (state.listeners[t] || []).filter((x) => x !== fn); }
  }
  const ctx = {
    setOptions(opts) { state.options.push(opts); },
    async requestSession() {
      state.session = {
        getReceiverFriendlyName: () => 'Living Room TV',
        async loadMedia(req) {
          state.loaded.push(JSON.parse(JSON.stringify(req)));
          if (state.holdNext) {
            state.holdNext = false;
            await new Promise((resolve, reject) => {
              window.__FINISH_LOAD__ = (ok) => {
                delete window.__FINISH_LOAD__;
                if (ok) resolve();
                else reject({code: 'load_media_failed'});
              };
            });
          }
        },
        endSession() {
          state.session = null;
          if (state.player) state.player.isConnected = false;
          emit(state.ctxListeners, 'sessionStateChanged', { sessionState: 'SESSION_ENDED' });
        },
        getMediaSession() {
          return {
            editTracksInfo(req, ok) { state.activeTracks = req.activeTrackIds; ok(); },
            addUpdateListener() {}, removeUpdateListener() {},
          };
        },
        addMessageListener(ns, fn) { (state.messageListeners[ns] = state.messageListeners[ns] || []).push(fn); },
        removeMessageListener(ns, fn) { state.messageListeners[ns] = (state.messageListeners[ns] || []).filter((x) => x !== fn); },
      };
    },
    getCurrentSession() { return state.session; },
    addEventListener(t, fn) { (state.ctxListeners[t] = state.ctxListeners[t] || []).push(fn); },
    removeEventListener(t, fn) { state.ctxListeners[t] = (state.ctxListeners[t] || []).filter((x) => x !== fn); },
  };
  window.__CAST_DELIVER__ = (ns, message) => { for (const fn of (state.messageListeners[ns] || [])) fn(ns, message); };

  window.chrome = window.chrome || {};
  window.chrome.cast = {
    AutoJoinPolicy: { ORIGIN_SCOPED: 'origin_scoped' },
    Image: class { constructor(url) { this.url = url; } },
    media: {
      DEFAULT_MEDIA_RECEIVER_APP_ID: 'CC1AD845',
      GenericMediaMetadata: class {},
      MediaInfo: class { constructor(contentId, contentType) { this.contentId = contentId; this.contentType = contentType; } },
      LoadRequest: class { constructor(media) { this.media = media; this.autoplay = true; this.currentTime = 0; } },
      Track: class { constructor(trackId, type) { this.trackId = trackId; this.type = type; } },
      TrackType: { TEXT: 'TEXT' },
      TextTrackType: { SUBTITLES: 'SUBTITLES' },
      EditTracksInfoRequest: class { constructor(ids) { this.activeTrackIds = ids; } },
    },
  };
  window.cast = {
    framework: {
      CastContext: { getInstance: () => ctx },
      CastContextEventType: { SESSION_STATE_CHANGED: 'sessionStateChanged' },
      SessionState: { SESSION_ENDED: 'SESSION_ENDED' },
      RemotePlayer,
      RemotePlayerController,
      RemotePlayerEventType: {
        IS_CONNECTED_CHANGED: 'isConnectedChanged', IS_PAUSED_CHANGED: 'isPausedChanged',
        CURRENT_TIME_CHANGED: 'currentTimeChanged', DURATION_CHANGED: 'durationChanged',
      },
    },
  };
})();
"""

# Google's CAF receiver framework, faked: a player manager that runs Prism's LOAD interceptor and
# plays the result in a <video>, an ERROR hook, and a context that records custom messages.
CAF_SHIM_SCRIPT = r"""
(() => {
  const sent = [];
  let loadInterceptor = null;
  const handlers = {};
  window.__RX_SENT__ = sent;
  const video = () => {
    let v = document.getElementById('rx-video');
    if (!v) {
      v = document.createElement('video');
      v.id = 'rx-video';
      v.muted = true;
      v.playsInline = true;
      v.style.cssText = 'position:fixed;inset:0;width:100%;height:100%;object-fit:contain;background:#000';
      document.body.prepend(v);
    }
    return v;
  };
  const player = {
    setMessageInterceptor(type, fn) { if (type === 'LOAD') loadInterceptor = fn; },
    addEventListener(type, fn) { (handlers[type] ??= []).push(fn); },
    getCurrentTimeSec: () => video().currentTime,
    getPlayerState: () => video().paused ? 'PAUSED' : 'PLAYING',
    async load(req) {
      const out = loadInterceptor ? await loadInterceptor(req) : req;
      if (!out) return;
      const v = video();
      v.src = out.media.contentUrl || out.media.contentId;
      if (out.currentTime) v.currentTime = out.currentTime;
      if (out.autoplay !== false) await v.play();
    },
  };
  const ctx = {
    getPlayerManager: () => player,
    start(opts) { window.__RX_STARTED__ = opts; },
    sendCustomMessage(ns, senderId, msg) { sent.push({ ns, msg }); },
  };
  window.__RX_LOAD__ = (req) => player.load(req);
  window.__RX_EVENT__ = (type, event = {}) => handlers[type].forEach(fn => fn(event));
  window.cast = {
    framework: {
      CastReceiverContext: { getInstance: () => ctx },
      messages: { MessageType: { LOAD: 'LOAD' }, PlayerState: { PAUSED: 'PAUSED', PLAYING: 'PLAYING' } },
      events: {
        EventType: { ERROR: 'ERROR', REQUEST_STOP: 'REQUEST_STOP', MEDIA_FINISHED: 'MEDIA_FINISHED' },
        EndedReason: { END_OF_STREAM: 'END_OF_STREAM', STOPPED: 'STOPPED' },
      },
      system: { MessageType: { JSON: 'JSON' } },
    },
  };
})();
"""


def start_import(page, files, library=None):
    """Selects `files` in Settings -> Import, lets unidentified ones through and starts the upload."""
    go(page, "settings", "import")
    if library:
        page.get_by_test_id("import-library-select").select_option(library)
    page.get_by_test_id("import-file-input").set_input_files([str(f) for f in files])
    for f in files:
        row = page.get_by_test_id(f"import-row-{f.name}")
        # Each file is identified first; wait until it's Ready or asks to be resolved.
        wait_until(
            lambda: "Identifying" not in row.inner_text(), 30, f"{f.name} to finish identifying"
        )
        if page.get_by_test_id(f"import-resolve-{f.name}").count() > 0:
            row.get_by_label("Upload anyway").check()
    page.get_by_test_id("start-import-upload-btn").click()


def import_files(page, files):
    """Uploads `files` through Settings -> Import to the library's encrypted S3 source."""
    start_import(page, files)
    for f in files:
        row = page.get_by_test_id(f"import-row-{f.name}")
        wait_until(
            lambda: page.get_by_test_id(f"import-done-{f.name}").count() > 0 or "Failed" in row.inner_text(),
            60, f"{f.name} to upload",
        )
        assert page.get_by_test_id(f"import-done-{f.name}").count() > 0, row.inner_text()


def ensure_encrypted_movie(ctx):
    api, page = ctx["api"], ctx["admin_page"]
    found = movie_by_title(api, ENC_TITLE)
    if found:
        return found
    upload = ctx["video_upload"]
    go(page, "settings", "import")
    page.get_by_test_id("import-file-input").set_input_files([str(upload)])
    page.wait_for_timeout(800)
    if page.get_by_test_id(f"import-resolve-{upload.name}").count() > 0:
        page.get_by_test_id(f"import-row-{upload.name}").get_by_label("Upload anyway").check()
    page.get_by_test_id("start-import-upload-btn").click()
    page.get_by_test_id(f"import-done-{upload.name}").wait_for(timeout=30_000)
    return wait_until(lambda: movie_by_title(api, ENC_TITLE), 60, "encrypted movie to be catalogued")


def set_app_id(page, value):
    go(page, "admin", "settings")
    page.get_by_test_id("admin-edit-cast").click()
    dialog = page.get_by_test_id("cast-receiver-dialog")
    dialog.wait_for()
    if value:
        page.get_by_test_id("cast-receiver-app-id").fill(value)
        page.get_by_test_id("cast-receiver-save").click()
    else:
        page.get_by_test_id("cast-receiver-clear").click()
    dialog.wait_for(state="detached")


@contextmanager
def expect_cast_revocation(page):
    # Blocking on an unauthenticated GET here can leave Playwright's
    # intercepted DELETE queued until after the test times out.
    def revocation(response):
        return response.request.method == "DELETE" and urlsplit(response.url).path.startswith("/api/v1/cast/links/")

    with page.expect_response(revocation, timeout=20_000) as revoked:
        yield
    assert revoked.value.status == 204, revoked.value.status


def exercise_cast_startup(page, base):
    cast = page.get_by_test_id("chromecast-btn")
    video = page.get_by_test_id("prism-video-element")

    def listener_count():
        return page.evaluate("""() => {
            const state = window.__CAST_MOCK__;
            return [state.listeners, state.ctxListeners, state.messageListeners]
                .flatMap(bag => Object.values(bag)).flat().length;
        }""")

    def direct_url(response):
        token = response.json()["url"].rsplit("/", 1)[1]
        return f"{base}/api/v1/cast/direct/{token}"

    def hold_load():
        page.evaluate("() => window.__CAST_MOCK__.holdNext = true")
        with page.expect_response("**/api/v1/cast/links") as issuing:
            cast.click()
        page.wait_for_function("() => Boolean(window.__FINISH_LOAD__)", timeout=5000)
        url = direct_url(issuing.value)
        assert unauthed_get(url)[0] == 200
        return url

    def close_before_reply(route):
        reply = route.fetch()
        assert unauthed_get(direct_url(reply))[0] == 200
        page.get_by_test_id("close-player-btn").click()
        page.get_by_test_id("video-player-modal").wait_for(state="detached")
        route.fulfill(response=reply)

    attempts = page.evaluate("() => window.__CAST_MOCK__.loaded.length")
    page.route("**/api/v1/cast/links", close_before_reply, times=1)
    with expect_cast_revocation(page), page.expect_response("**/api/v1/cast/links") as late:
        cast.click()
    late_url = direct_url(late.value)
    assert unauthed_get(late_url)[0] == 401
    assert page.evaluate("() => window.__CAST_MOCK__.loaded.length") == attempts
    assert listener_count() == 0
    print("[ok] Closed sender: late direct link went from 200 to 401 without LOAD")

    page.get_by_test_id("detail-play-btn").click()
    advancing = """start => {
        const video = document.querySelector('[data-testid="prism-video-element"]');
        return video?.readyState >= 2 && !video.paused && video.currentTime > start + 0.2;
    }"""
    page.wait_for_function(advancing, arg=0, timeout=10_000)
    failed_url = hold_load()
    stopped_at = video.evaluate("video => video.currentTime")
    with expect_cast_revocation(page):
        page.evaluate("() => window.__FINISH_LOAD__(false)")
    assert unauthed_get(failed_url)[0] == 401
    assert listener_count() == 0
    assert video.evaluate("video => !video.paused"), "rejected LOAD left the local movie paused"
    page.wait_for_function(advancing, arg=stopped_at, timeout=5000)
    video.evaluate("video => video.pause()")
    paused_url = hold_load()
    with expect_cast_revocation(page):
        page.evaluate("() => window.__FINISH_LOAD__(false)")
    assert unauthed_get(paused_url)[0] == 401
    assert video.evaluate("video => video.paused") and listener_count() == 0
    print("[ok] Rejected LOAD: kept playing or stayed paused, both links revoked, no sender listeners")

    video.evaluate("video => video.play()")
    pending_url = hold_load()
    with expect_cast_revocation(page):
        page.evaluate("() => window.__CAST_MOCK__.session.endSession(true)")
    assert unauthed_get(pending_url)[0] == 401
    assert listener_count() == 0 and cast.is_enabled() and video.evaluate("video => !video.paused")
    page.evaluate("() => window.__FINISH_LOAD__(true)")
    assert listener_count() == 0 and page.get_by_test_id("cast-active-bar").count() == 0
    print("[ok] Receiver disconnect during LOAD: late success did not restore Cast controls or listeners")


def cast_without_service_workers(ctx, movie, *, small):
    api = ctx["api"]
    receiver = ctx["browser"].new_context(service_workers="block")
    receiver.route(CAF_RECEIVER_URL, lambda route: route.fulfill(status=200, content_type="text/javascript", body=CAF_SHIM_SCRIPT))
    page = receiver.new_page()
    page.set_default_timeout(15_000)
    storage, streams = [], []

    def observe(response):
        url = urlsplit(response.url)
        if url.port == ctx["minio_port"] and response.request.method == "GET":
            storage.append((response.status, int(response.headers["content-length"])))
        if url.path.startswith("/api/v1/cast/stream/"):
            streams.append(response.status)

    page.on("response", observe)
    link = api("POST", "/api/v1/cast/links", {
        "receiver": "chromecast", "item_id": movie["id"], "custom_receiver": True,
    })
    try:
        assert link["direct"]
        page.goto(f"{ctx['base']}/cast-receiver/", wait_until="networkidle")
        page.evaluate("req => window.__RX_LOAD__(req)", {
            "media": {"contentId": link["url"], "contentType": link["content_type"]},
        })
        page.wait_for_function("""() => {
            const video = document.getElementById('rx-video');
            return !video.paused && video.readyState >= 2 && video.videoWidth > 0 && video.currentTime > 0;
        }""")
        mode = page.locator("#prism-receiver-status").get_attribute("data-mode")
        source = page.locator("#rx-video").evaluate("media => media.src")
        if small:
            assert mode == "direct-encrypted" and source.startswith("blob:") and not streams
            assert len(storage) == 1 and storage[0][0] == 200 and 0 < storage[0][1] <= 2 * 1024 * 1024, storage
            page.evaluate("() => window.__RX_EVENT__('REQUEST_STOP')")
            assert not page.evaluate("url => fetch(url).then(() => true, () => false)", source)
            print(f"[ok] Cast without service workers: played a {storage[0][1]}-byte blob, revoked it on stop")
        else:
            assert mode == "worker" and source == link["url"]
            assert not storage and streams and all(status == 206 for status in streams), (storage, streams)
            print("[ok] Cast without service workers: large movie played from worker ranges without a direct download")
    finally:
        receiver.close()
        api("DELETE", f"/api/v1/cast/links/{link['id']}")


def section_cast_receiver(ctx):
    api, page, base = ctx["api"], ctx["admin_page"], ctx["base"]
    assert api("GET", "/api/v1/cast/config")["receiver_app_id"] is None

    # A bad app ID is refused in the dialog with the worker's message; a good one is saved.
    go(page, "admin", "settings")
    page.get_by_test_id("cast-receiver-state").wait_for()
    assert page.get_by_test_id("cast-receiver-state").inner_text() == "Default"
    page.get_by_test_id("admin-edit-cast").click()
    page.get_by_test_id("cast-receiver-dialog").wait_for()
    assert page.get_by_test_id("cast-receiver-url").input_value() == f"{base}/cast-receiver/"
    page.get_by_test_id("cast-receiver-app-id").fill("NOPE")
    page.get_by_test_id("cast-receiver-save").click()
    page.get_by_text("A Cast app ID is 8 hexadecimal characters").wait_for(timeout=5000)
    page.get_by_test_id("cast-receiver-app-id").fill(APP_ID.lower())
    shot(ctx, page, "cast-receiver-dialog", phone=True)
    page.get_by_test_id("cast-receiver-save").click()
    page.get_by_test_id("cast-receiver-dialog").wait_for(state="detached")
    wait_until(lambda: page.get_by_test_id("cast-receiver-state").inner_text() == APP_ID, 5, "app ID badge")
    cfg = api("GET", "/api/v1/cast/config")
    assert cfg == {"receiver_app_id": APP_ID, "source": "setting", "receiver_path": "/cast-receiver/"}, cfg
    print("[ok] Admin: app ID validated, saved and shown with the receiver URL")

    encrypted = ensure_encrypted_movie(ctx)
    cast_without_service_workers(ctx, encrypted, small=True)

    # The sender: a signed-in browser with the mocked sender SDK.
    sctx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900})
    sctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
        + SENDER_MOCK_SCRIPT
    )
    spage = sctx.new_page()
    spage.on("console", lambda m: print(f"[sender:{m.type}] {m.text}") if m.type == "error" else None)
    spage.goto(base, wait_until="networkidle")
    spage.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    go(spage, "watch", "movies")
    spage.get_by_test_id(f"media-card-{ENC_TITLE}").click(position={"x": 20, "y": 20})
    spage.get_by_test_id("detail-play-btn").click()
    spage.get_by_test_id("video-player-modal").wait_for(timeout=15_000)
    exercise_cast_startup(spage, base)
    spage.get_by_test_id("chromecast-btn").click()
    spage.get_by_test_id("cast-active-bar").wait_for(timeout=10_000)
    mock = spage.evaluate("() => window.__CAST_MOCK__")
    assert mock["options"][-1]["receiverApplicationId"] == APP_ID, mock["options"]
    load = mock["loaded"][-1]
    cast_url = load["media"]["contentId"]
    assert "/api/v1/cast/stream/" in cast_url
    token = cast_url.rsplit("/", 1)[1]
    status, body = unauthed_get(f"{base}/api/v1/cast/direct/{token}")
    direct = json.loads(body)
    assert status == 200 and direct["decryption"] and f"127.0.0.1:{ctx['minio_port']}" in direct["url"], status
    print("[ok] Sender: launched app " + APP_ID + " and got a direct link for the encrypted S3 file")

    # The TV: the worker's receiver page on the fake CAF framework.
    rctx = ctx["browser"].new_context(viewport={"width": 1280, "height": 720})
    rec = {"minio": [], "worker_media": []}

    def on_request(req):
        if f"127.0.0.1:{ctx['minio_port']}" in req.url:
            rec["minio"].append((req.method, req.headers.get("range", "")))
        if any(f"{base}{p}" in req.url for p in ("/api/v1/cast/stream/", "/api/v1/cast/hls/", "/api/v1/stream/")):
            rec["worker_media"].append(req.method)

    rctx.on("request", on_request)
    rctx.route(CAF_RECEIVER_URL, lambda route: route.fulfill(status=200, content_type="text/javascript", body=CAF_SHIM_SCRIPT))
    rpage = rctx.new_page()
    receiver_errors = []
    rpage.on("pageerror", lambda error: receiver_errors.append(error.name))
    rpage.goto(base, wait_until="networkidle")
    rpage.evaluate("async () => { await navigator.serviceWorker.register('/prism-media-sw.js'); await navigator.serviceWorker.ready; }")
    rpage.goto(f"{base}/cast-receiver/", wait_until="networkidle")
    rpage.wait_for_function("() => document.getElementById('prism-receiver-status')?.textContent === 'Ready to cast'", timeout=10_000)
    started = rpage.evaluate("() => window.__RX_STARTED__")
    assert started == {"customNamespaces": {"urn:x-cast:art.arcane.prism": "JSON"}}, started

    before = library_bytes(api, ctx["library"]["id"])
    request = {"media": {"contentId": cast_url, "contentType": load["media"]["contentType"]}}
    def load_receiver():
        rpage.evaluate("req => window.__RX_LOAD__(req)", request)
        return rpage.evaluate("() => document.getElementById('rx-video').src")

    def range_status(url):
        return rpage.evaluate("async url => (await fetch(url, {headers: {Range: 'bytes=0-15'}})).status", url)

    src = load_receiver()
    rpage.wait_for_function(
        "() => document.getElementById('prism-receiver-status')?.dataset.mode === 'direct-encrypted'", timeout=20_000
    )
    rpage.wait_for_function("() => (document.getElementById('rx-video')?.currentTime ?? 0) > 1.5", timeout=30_000)
    assert src.startswith(f"{base}/cast-receiver/media/"), "expected the service-worker stream"
    assert not urlsplit(src).query and direct["decryption"]["source_object_id"] not in src
    assert len(urlsplit(src).path.split("/")[-1]) == 36 and stored_file_keys(rpage) == 0
    assert range_status(src) == 206 and range_status(src + "?d=retired") == 410
    ranged = [r for m, r in rec["minio"] if m == "GET" and r.startswith("bytes=")]
    assert ranged, f"the receiver made no ranged MinIO reads: {rec['minio'][:5]}"
    assert rec["worker_media"] == [], rec["worker_media"]
    after = library_bytes(api, ctx["library"]["id"])
    assert after == before, f"worker served {after - before} media bytes during the direct cast"
    print(f"[ok] TV: played straight from MinIO ({len(ranged)} ranged reads), decrypted in the receiver tab; "
          f"library traffic {before} -> {after} bytes")
    rpage.screenshot(path=str(ctx["tmp"] / "tv.png"))
    if os.environ.get("PRISM_P5_SHOTS"):
        rpage.screenshot(path=str(Path(os.environ["PRISM_P5_SHOTS"]) / "p5-tv-cast-receiver-direct.png"))

    # The receiver's status reaches the sender's cast bar.
    def relay():
        for m in rpage.evaluate("() => window.__RX_SENT__.splice(0)"):
            spage.evaluate("([ns, msg]) => window.__CAST_DELIVER__(ns, JSON.stringify(msg))", [m["ns"], m["msg"]])

    relay()
    status_el = spage.get_by_test_id("cast-receiver-status")
    status_el.wait_for(timeout=5000)
    assert status_el.get_attribute("data-mode") == "direct-encrypted"
    assert "Decrypting on the TV" in status_el.inner_text(), status_el.inner_text()
    shot(ctx, spage, "cast-receiver-status", reveal=spage.get_by_test_id("cast-active-bar"))

    # A playback error on the direct copy falls back once to the worker stream, and the counter
    # now moves: it does count worker bytes.
    replacement = load_receiver()
    assert src != replacement and range_status(src) == 410 and range_status(replacement) == 206
    rpage.evaluate("() => window.__RX_EVENT__('REQUEST_STOP')")
    assert range_status(replacement) == 410
    finished = load_receiver()
    rpage.evaluate("() => window.__RX_EVENT__('MEDIA_FINISHED', {endedReason: 'END_OF_STREAM'})")
    assert range_status(finished) == 410

    def shorten_expiry(route):
        response = route.fetch()
        assert response.headers["cache-control"] == "no-store"
        data = response.json()
        data["expires_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 10))
        route.fulfill(response=response, json=data)

    rpage.route("**/api/v1/cast/direct/*", shorten_expiry, times=1)
    expiring = load_receiver()
    assert range_status(expiring) == 206
    wait_until(lambda: range_status(expiring) == 410, 30, "receiver expired cached data")
    assert not rec["worker_media"] and library_bytes(api, ctx["library"]["id"]) == after
    print("[ok] Opaque Cast URL retired after replacement, stop, finish and a shortened credential deadline")

    src = load_receiver()
    rpage.evaluate("() => { document.getElementById('rx-video').currentTime = 8.25; }")
    rpage.wait_for_function("() => !document.getElementById('rx-video').seeking")
    rpage.evaluate("() => window.__RX_EVENT__('ERROR', {detailedErrorCode: 104})")
    rpage.wait_for_function("() => document.getElementById('rx-video')?.src?.includes('/api/v1/cast/stream/')", timeout=10_000)
    rpage.wait_for_function("""() => {
        const video = document.getElementById('rx-video');
        return !video.paused && !video.seeking && video.readyState >= 2 && video.currentTime > 8.5;
    }""", timeout=5_000)
    relay()
    wait_until(lambda: status_el.get_attribute("data-mode") == "worker", 5, "sender to show the fallback")
    assert "failed to play (CAF 104)" in status_el.inner_text(), status_el.inner_text()
    wait_until(lambda: library_bytes(api, ctx["library"]["id"]) > after, 10, "worker bytes after the fallback")
    assert range_status(src) == 410 and not receiver_errors, receiver_errors
    print("[ok] Fallback: CAF error switched the TV to the worker stream; the sender says why; the counter moved")

    # Stopping the cast revokes the link: the direct endpoint stops answering.
    with expect_cast_revocation(spage):
        spage.get_by_test_id("cast-disconnect-btn").click()
    spage.get_by_test_id("cast-active-bar").wait_for(state="detached", timeout=5000)
    assert unauthed_get(f"{base}/api/v1/cast/direct/{token}")[0] == 401
    print("[ok] Stop revoked the link (direct endpoint 401)")

    # Clearing the app ID goes back to the Default Media Receiver and plain worker links.
    set_app_id(page, None)
    wait_until(lambda: page.get_by_test_id("cast-receiver-state").inner_text() == "Default", 5, "Default badge")
    spage.get_by_test_id("chromecast-btn").click()
    spage.get_by_test_id("cast-active-bar").wait_for(timeout=10_000)
    mock = spage.evaluate("() => window.__CAST_MOCK__")
    assert mock["options"][-1]["receiverApplicationId"] == "CC1AD845", mock["options"]
    token2 = mock["loaded"][-1]["media"]["contentId"].rsplit("/", 1)[1]
    assert unauthed_get(f"{base}/api/v1/cast/direct/{token2}")[0] == 404
    assert spage.get_by_test_id("cast-receiver-status").count() == 0
    spage.get_by_test_id("cast-disconnect-btn").click()
    print("[ok] No app ID: Default Media Receiver, no direct delivery, no receiver status")
    sctx.close()
    rctx.close()


# WebKit's AirPlay surface on media elements, mocked: the picker counts calls and the test flips
# the wireless target. The Media Session's action handlers are recorded so the test can press them.
AIRPLAY_MOCK_SCRIPT = r"""
(() => {
  window.__AIRPLAY_PICKER_CALLS__ = 0;
  let wireless = false;
  Object.defineProperty(HTMLMediaElement.prototype, 'webkitCurrentPlaybackTargetIsWireless', {
    configurable: true,
    get() { return wireless; },
  });
  HTMLMediaElement.prototype.webkitShowPlaybackTargetPicker = function() { window.__AIRPLAY_PICKER_CALLS__ += 1; };
  window.__SET_AIRPLAY_WIRELESS__ = (val) => {
    wireless = val;
    document.querySelector('[data-testid="prism-audio-element"]')
      .dispatchEvent(new Event('webkitcurrentplaybacktargetiswirelesschanged'));
  };
  window.__MS_HANDLERS__ = {};
  if (navigator.mediaSession) {
    const orig = navigator.mediaSession.setActionHandler.bind(navigator.mediaSession);
    navigator.mediaSession.setActionHandler = (action, fn) => {
      window.__MS_HANDLERS__[action] = fn;
      try { orig(action, fn); } catch (e) {}
    };
  }
})();
"""


def encrypted_tracks(ctx):
    api, titles = ctx["api"], ALBUM[2]

    def tracks():
        return {t["title"]: t for t in api("GET", "/api/v1/listen/items?kind=track")}

    if not all(t in tracks() for t in titles):
        import_files(ctx["admin_page"], ctx["track_uploads"])
        wait_until(lambda: all(t in tracks() for t in titles), 90, "encrypted tracks to be catalogued")
    return tracks()


def section_airplay(ctx):
    api, base = ctx["api"], ctx["base"]
    album, artist, titles = ALBUM
    first = encrypted_tracks(ctx)[titles[0]]
    detail = api("GET", f"/api/v1/items/{first['id']}")
    assert detail["files"][0]["is_encrypted_s3"] is True, detail["files"]

    actx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900})
    actx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
        + AIRPLAY_MOCK_SCRIPT
    )
    page = actx.new_page()
    page.on("console", lambda m: print(f"[airplay:{m.type}] {m.text}") if m.type == "error" else None)
    page.on("pageerror", lambda e: print(f"[airplay:pageerror] {e}"))
    page.goto(base, wait_until="networkidle")
    page.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    audio = '[data-testid="prism-audio-element"]'
    src = lambda: page.evaluate(f"() => document.querySelector('{audio}').src")  # noqa: E731
    pos = lambda: page.evaluate(f"() => document.querySelector('{audio}').currentTime")  # noqa: E731

    go(page, "listen", "music")
    page.get_by_test_id(f"track-row-{titles[0]}").get_by_role("button", name=f"Play {titles[0]}").click()
    # Recent tracks are newest first, so queue the second one explicitly for the next-track step.
    page.get_by_test_id(f"track-row-{titles[1]}").get_by_role("button", name="Add to queue").click()
    page.wait_for_function(f"() => document.querySelector('{audio}')?.src?.startsWith('blob:')", timeout=20_000)
    page.wait_for_function(f"() => document.querySelector('{audio}').currentTime > 1", timeout=20_000)
    page.evaluate(f"() => {{ document.querySelector('{audio}').currentTime = 12; }}")
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-sheet").wait_for()

    # The Media Session has the track (what Safari hands an AirPlay receiver).
    meta = page.evaluate("() => { const m = navigator.mediaSession.metadata; return m && { title: m.title, artist: m.artist, album: m.album, artwork: m.artwork.map(a => a.src) }; }")
    assert meta and meta["title"] == titles[0] and meta["artist"] == artist and meta["album"] == album, meta
    if first.get("poster_artifact_id"):
        assert any("/api/v1/artifacts/" in a for a in meta["artwork"]), meta

    page.get_by_test_id("airplay-btn").click()
    assert page.evaluate("() => window.__AIRPLAY_PICKER_CALLS__") == 1

    def disconnect_before_reply(route):
        response = route.fetch()
        assert unauthed_get(response.json()["url"], "bytes=0-15")[0] == 206
        page.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(false)")
        route.fulfill(response=response)

    original = src()
    page.route("**/api/v1/cast/links", disconnect_before_reply, times=1)
    with expect_cast_revocation(page), page.expect_response("**/api/v1/cast/links") as late:
        page.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(true)")
    late_url = late.value.json()["url"]
    assert unauthed_get(late_url, "bytes=0-15")[0] == 401
    assert src() == original and pos() >= 12, "late response replaced or rewound local audio"
    assert page.get_by_test_id("airplay-btn").get_attribute("data-active") == "false"
    print("[ok] AirPlay disconnect during link creation: late URL went from 206 to 401 without changing the local track")

    page.get_by_test_id("prism-audio-element").evaluate("audio => audio.playbackRate = 1.25")

    def disconnect_before_metadata(route):
        assert page.get_by_test_id("prism-audio-element").evaluate("audio => audio.readyState") == 0
        page.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(false)")
        route.abort()

    page.route("**/api/v1/cast/stream/**", disconnect_before_metadata, times=1)
    with expect_cast_revocation(page), page.expect_request("**/api/v1/cast/stream/**") as interrupted:
        page.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(true)")
    page.wait_for_function("""original => {
        const audio = document.querySelector('[data-testid="prism-audio-element"]');
        return audio.src === original && !audio.seeking && audio.readyState >= 2;
    }""", arg=original, timeout=10_000)
    restored = page.get_by_test_id("prism-audio-element").evaluate("audio => [audio.currentTime, audio.paused, audio.playbackRate]")
    assert restored[0] >= 12 and restored[1:] == [False, 1.25], restored
    assert unauthed_get(interrupted.value.url, "bytes=0-15")[0] == 401
    print(f"[ok] AirPlay disconnect before metadata: original track playing at {restored[0]:.1f}s and 1.25x")

    page.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(true)")
    page.wait_for_function(f"() => document.querySelector('{audio}').src.includes('/api/v1/cast/stream/')", timeout=10_000)
    link1 = src()
    page.wait_for_function(f"() => document.querySelector('{audio}').currentTime >= 11.5", timeout=10_000)
    assert page.get_by_test_id("prism-audio-element").evaluate("audio => audio.playbackRate") == 1.25
    assert page.get_by_test_id("airplay-btn").get_attribute("data-active") == "true"
    status, chunk = unauthed_get(link1, "bytes=0-15")
    assert status == 206 and len(chunk) == 16, status
    print(f"[ok] AirPlay on: the encrypted track moved to a signed worker URL at {pos():.1f}s")

    # Collapsing the sheet no longer tears AirPlay down.
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-sheet").wait_for(state="detached")
    page.wait_for_timeout(500)
    assert src() == link1 and unauthed_get(link1, "bytes=0-15")[0] == 206
    print("[ok] Collapsing Now Playing kept the AirPlay link")

    go(page, "watch", "movies")
    page.get_by_test_id("media-card-Comet Trail").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    page.wait_for_function("document.querySelector('[data-testid=prism-video-element]')?.currentTime > .5")
    assert page.evaluate("navigator.mediaSession.metadata?.title") == "Comet Trail"
    assert src() == link1 and unauthed_get(link1, "bytes=0-15")[0] == 206
    assert page.get_by_test_id("prism-audio-element").evaluate("audio => !audio.paused")
    page.get_by_test_id("close-player-btn").click()
    page.wait_for_function("title => navigator.mediaSession.metadata?.title === title", arg=titles[0])
    assert src() == link1 and page.get_by_test_id("prism-audio-element").evaluate("audio => !audio.paused")
    print("[ok] Watch held the media keys without interrupting the wireless song or replacing its link")

    # The next track (pressed through the Media Session) gets its own link; the old one ends.
    with expect_cast_revocation(page):
        page.evaluate("() => window.__MS_HANDLERS__.nexttrack()")
    page.wait_for_function(
        f"(old) => {{ const s = document.querySelector('{audio}').src; return s.includes('/api/v1/cast/stream/') && s !== old; }}",
        arg=link1, timeout=20_000,
    )
    link2 = src()
    assert page.get_by_test_id("mini-player-title").inner_text() == titles[1]
    assert unauthed_get(link1)[0] == 401
    print("[ok] Next track under AirPlay: new signed link, previous one revoked")

    # AirPlay off: back to a local blob: at the same spot, and the link is revoked.
    page.wait_for_function(f"() => document.querySelector('{audio}').currentTime > 2", timeout=20_000)
    page.get_by_test_id("prism-audio-element").evaluate("audio => { audio.currentTime = 9; audio.playbackRate = 1.25; }")
    with expect_cast_revocation(page):
        page.evaluate("() => window.__SET_AIRPLAY_WIRELESS__(false)")
    page.wait_for_function(f"() => document.querySelector('{audio}').src.startsWith('blob:')", timeout=10_000)
    page.wait_for_function(f"() => document.querySelector('{audio}').currentTime > 9.1", timeout=10_000)
    assert page.get_by_test_id("prism-audio-element").evaluate("audio => audio.playbackRate") == 1.25
    assert unauthed_get(link2)[0] == 401
    meta = page.evaluate("() => navigator.mediaSession.metadata?.title")
    assert meta == titles[1], meta
    print(f"[ok] AirPlay off: back on a local blob: at {pos():.1f}s, link revoked")
    page.get_by_test_id("mini-player-expand").click()
    shot(ctx, page, "airplay-now-playing", reveal=page.get_by_test_id("now-playing-sheet"))
    actx.close()


# ---- mpv sidecar subtitles --------------------------------------------------------------------

def decoded_preview_url(page):
    return page.get_by_test_id("trickplay-preview").evaluate("""async node => {
        const image = new Image();
        const background = getComputedStyle(node.firstElementChild).backgroundImage;
        image.src = background.slice(5, -2);
        if (!image.src.startsWith('blob:')) throw new Error('preview must use a private object URL');
        await image.decode();
        const [left, top, width, height] = node.dataset.xywh.split(',').map(Number);
        if (left + width > image.naturalWidth || top + height > image.naturalHeight) {
            throw new Error('timeline crop outside decoded sprite');
        }
        return image.src;
    }""", timeout=5_000)


def assert_preview_released(page, sprite_url):
    page.wait_for_function("""async url => {
        try { await fetch(url); return false; } catch { return true; }
    }""", arg=sprite_url, timeout=5_000)


def section_mpv_sidecars(ctx):
    api, base = ctx["api"], ctx["base"]
    movie = wait_until(lambda: movie_by_title(api, "Comet Trail"), 60, "local movie catalogued")

    def subtitle_files():
        return [f for f in api("GET", f"/api/v1/items/{movie['id']}")["files"] if f["role"] == "subtitle"]

    wait_until(lambda: len(subtitle_files()) == 2, 30, "the scanner to file both sidecars")
    wait_until(lambda: api("GET", f"/api/v1/items/{movie['id']}").get("trickplay_vtt_artifact_id"), 60, "Comet Trail previews")

    mctx = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    mctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
        + "localStorage.setItem('prism.player.engine', 'mpv');\n" + MPV_BRIDGE_SCRIPT
    )
    page = mctx.new_page()
    page.on("pageerror", lambda e: print(f"[mpv:pageerror] {e}"))
    page.goto(base, wait_until="networkidle")
    page.get_by_test_id("watch-tab").wait_for(timeout=15_000)

    def open_movie():
        go(page, "watch", "movies")
        page.get_by_test_id("media-card-Comet Trail").click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").click()
        page.get_by_test_id("video-player-modal").wait_for(timeout=15_000)

    open_movie()
    page.wait_for_function("() => document.querySelector('[data-testid=\"video-player-modal\"]')?.dataset.engine === 'mpv'", timeout=15_000)
    load = next(c for c in page.evaluate("() => window.__MPV_CALLS__") if c[0] == "load")[1]
    subs = sorted(load["subtitles"], key=lambda s: s["title"])
    assert [(s["title"], s["lang"]) for s in subs] == [("English", "en"), ("French (Forced)", "fr")], subs
    assert all(s["url"].startswith(f"{base}/api/v1/subtitles/") and "token=" in s["url"] for s in subs), subs
    # What mpv fetches is WebVTT (the SRT converted), readable with only the URL's token.
    text = page.evaluate("async (u) => (await fetch(u)).text()", subs[0]["url"])
    assert text.startswith("WEBVTT") and "The comet is early." in text, text
    page.evaluate("() => __MPV_EMIT__({ kind: 'duration', duration_ms: 8000 })")
    page.get_by_test_id("mpv-seek").hover()
    sprite_url = decoded_preview_url(page)

    # mpv reports a sidecar it couldn't read; the stage says so and keeps playing.
    page.evaluate("() => __MPV_EMIT__({ kind: 'error', message: 'French (Forced) didn\\'t load: mpv_command(sub-add): loading failed (-13)' })")
    page.get_by_test_id("mpv-notice").wait_for(timeout=5_000)
    assert "French (Forced) didn't load" in page.get_by_test_id("mpv-notice").inner_text()
    shot(ctx, page, "mpv-sidecar-notice", phone=False)
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached")
    assert_preview_released(page, sprite_url)

    # The HTML5 player gets the same files as <track> elements.
    go(page, "settings", "watch")
    page.get_by_test_id("settings-engine-html5").click()
    open_movie()
    video = page.get_by_test_id("prism-video-element")
    video.wait_for(timeout=15_000)
    tracks = video.locator("track")
    tracks.nth(1).wait_for(state="attached", timeout=15_000)
    labels = tracks.evaluate_all("tracks => tracks.map(track => track.label).sort()")
    assert labels == ["English", "French (Forced)"], labels
    page.get_by_test_id("close-player-btn").click()
    mctx.close()
    print("[ok] mpv sidecars: the scanner filed .srt and .vtt next to the movie; mpv gets them as token URLs "
          "(SRT served as WebVTT), shows a sidecar error without stopping, and HTML5 gets the same tracks")


# ---- Background offline sync ---------------------------------------------------------------------

# A phone shell's platform adapter with only what Settings -> Offline uses: the native sync,
# recording each call. Its last run finished five minutes ago.
PHONE_SYNC_MOCK_SCRIPT = r"""
(() => {
  window.__syncCalls = [];
  let status = { enabled: false, wifiOnly: true, chargingOnly: false, deviceId: null, held: [], last: null };
  const last = () => ({ downloaded: ["a"], removed: [], failed: [], heldFiles: 2, heldBytes: 2048, retry: false,
    finishedAt: Date.now() - 5 * 60 * 1000 });
  window.__PRISM_PLATFORM__ = {
    runtime: "mobile",
    async getSecret() { return null; },
    async setSecret() {},
    async deleteSecret() {},
    offlineSync: {
      async configure(args) {
        window.__syncCalls.push({ method: "configure", args });
        const { manifest, ...settings } = args;
        status = { ...status, ...settings, last: last() };
        return status;
      },
      async status() {
        window.__syncCalls.push({ method: "status", args: {} });
        return status;
      },
      async runNow(onProgress) {
        window.__syncCalls.push({ method: "runNow", args: {} });
        onProgress && onProgress({ title: "Orbiting Home", index: 0, total: 1 });
        return { downloaded: [], removed: [], heldFiles: 2, heldBytes: 2048, retry: false,
          failed: [{ mediaFileId: "x", title: "Local file", error: "\"Local file\" isn't on encrypted S3" }] };
      },
    },
  };
})();
"""


def run_live_phone(ctx, token, device_id, expect, tracks=None):
    """Run the native sync or car engine against this worker and the same phone vault."""
    out = ctx["tmp"] / f"live-sync-{expect}.json"
    env = os.environ.copy()
    env.update({
        "PRISM_LIVE_WORKER_URL": ctx["base"], "PRISM_LIVE_ACCESS_TOKEN": token, "PRISM_LIVE_DEVICE_ID": device_id,
        "PRISM_LIVE_DIR": str(ctx["tmp"] / "phone"), "PRISM_LIVE_EXPECT": expect, "PRISM_LIVE_RESULT": str(out),
    })
    if tracks:
        env.update({"PRISM_LIVE_TRACK": tracks[0]["id"], "PRISM_LIVE_VAULT_TRACK": tracks[1]["id"]})
    proc = subprocess.run(
        ["swift", "test", "--package-path", str(ROOT / "packages/mobile-native/ios/PrismNativeCore"),
         "--filter", "CarEncryptedPlaybackLiveTests" if tracks else "OfflineSyncLiveTests"],
        env=env, capture_output=True, text=True, timeout=180,
    )
    assert proc.returncode == 0 and out.exists(), (proc.stdout + proc.stderr)[-4000:]
    return json.loads(out.read_text())


def check_vault_repair(vault, paths, planned, uploads, sync):
    assert set(paths) == set(planned)
    for path in paths.values():
        assert path.resolve().parent == vault.resolve() and path.is_file() and not path.is_symlink()
    missing, truncated = paths.values()
    missing.unlink()
    truncated.write_bytes(b"cut")
    sync()
    for file_id, path in paths.items():
        assert path.read_bytes() == uploads[planned[file_id]["item_id"]], f"{file_id} didn't recover the original"


def check_interrupted_sign_out(api, device_id, root, partials):
    device = next(row for row in api("GET", "/api/v1/offline/devices")["devices"] if row["device_id"] == device_id)
    assert device["held_files"] == 0 and device["reported_at"] is None
    assert not list((root / "vault").glob("*"))
    partial, = partials.iterdir()
    assert partial.name.endswith(".enc.part") and partial.stat().st_size > 0
    print(f"[ok] {device_id}: session lost after {partial.stat().st_size} encrypted bytes, no vault copy or report")
    partial.unlink()


def android_offline_sync(ctx, playlist, planned, uploads):
    api = ctx["api"]
    device = "p5-android"
    companion = api("POST", "/api/v1/auth/companion", {
        "device_id": f"car-{device}", "device_name": "Android Auto and offline sync", "platform": "android",
    })
    endpoint = f"/api/v1/offline/devices/{device}"
    api("PUT", endpoint, {"device_name": "Android", "platform": "android", "budget_bytes": None})
    rule = {"kind": "playlist", "target_id": playlist["id"], "item_count": 10, "enabled": True}
    rule_id = api("POST", f"{endpoint}/rules", rule)["rules"][0]["id"]
    root = ctx["tmp"] / "android-phone"
    root.mkdir()
    env = {
        **os.environ, "PRISM_LIVE_WORKER_URL": ctx["base"], "PRISM_LIVE_ACCESS_TOKEN": companion["access_token"],
        "PRISM_LIVE_DEVICE_ID": device,
    }
    before = library_bytes(api, ctx["library"]["id"])
    run_android_live(root, env, "OfflineSyncLiveTest.signOutDuringDownload")
    check_interrupted_sign_out(api, device, root, root / "partial")
    run_android_live(root, env, "OfflineSyncLiveTest.download")
    assert library_bytes(api, ctx["library"]["id"]) == before, "Android sync used worker media bytes"
    entries = json.loads((root / "manifest.json").read_text())
    assert sorted(entry["mediaFileId"] for entry in entries) == sorted(planned)
    for entry in entries:
        item_id = planned[entry["mediaFileId"]]["item_id"]
        assert (root / "vault" / (entry["sourceObjectId"] + ".bin")).read_bytes() == uploads[item_id]

    def held():
        return next(row for row in api("GET", "/api/v1/offline/devices")["devices"] if row["device_id"] == device)["held_files"]

    assert held() == len(planned)
    print(f"[ok] Android sync: {len(entries)} exact originals in a fresh vault, zero worker media bytes")
    track, downloaded = uploads
    run_android_live(root, {
        **env, "PRISM_LIVE_TRACK": track, "PRISM_LIVE_VAULT_TRACK": downloaded,
    }, "CarS3PlaybackLiveTest.playAfterLinkExpiry")
    for item_id, original in uploads.items():
        assert (root / item_id).read_bytes() == original[1024:1088]
    paths = {entry["mediaFileId"]: root / "vault" / (entry["sourceObjectId"] + ".bin") for entry in entries}
    check_vault_repair(root / "vault", paths, planned, uploads, lambda: run_android_live(root, env, "OfflineSyncLiveTest.download"))
    assert held() == len(planned)
    print("[ok] Android sync: replaced a missing file and a truncated file byte for byte")
    assert library_bytes(api, ctx["library"]["id"]) == before, "Android Auto used worker media bytes"
    print("[ok] Android Auto: MinIO and offline vault ranges after link expiry, 22 s seek, zero worker media bytes")
    api("PUT", f"{endpoint}/rules/{rule_id}", {**rule, "enabled": False})
    run_android_live(root, env, "OfflineSyncLiveTest.removeAfterPause")
    assert sorted(json.loads((root / "removed.json").read_text())["removed"]) == sorted(planned)
    assert held() == 0 and not any((root / "vault").iterdir())
    print("[ok] Android sync: paused rule cleared the vault and reported zero files")


def section_offline_sync(ctx):
    api = ctx["api"]
    titles = ALBUM[2]
    tracks = encrypted_tracks(ctx)
    items = [tracks[title] for title in titles]
    playlist = api("POST", "/api/v1/playlists", {
        "name": "Road Trip", "description": None, "kind": "manual", "visibility": None,
        "smart_rules": None, "smart_sort": None, "smart_limit": None, "item_ids": [i["id"] for i in items],
    })["playlist"]

    # The phone's own session, as the app mints it for CarPlay and background sync.
    device_id = "p5-phone"
    companion = api("POST", "/api/v1/auth/companion", {
        "device_id": f"car-{device_id}", "device_name": "CarPlay and offline sync", "platform": "ios",
    })
    api("PUT", f"/api/v1/offline/devices/{device_id}", {"device_name": "iPhone", "platform": "ios", "budget_bytes": None})
    rule = api("POST", f"/api/v1/offline/devices/{device_id}/rules", {
        "kind": "playlist", "target_id": playlist["id"], "item_count": 10, "enabled": True,
    })["rules"][0]
    plan = api("GET", f"/api/v1/offline/plan?device_id={device_id}")
    planned = {f["media_file_id"]: f for f in plan["files"]}
    assert len(planned) == len(titles), plan

    run_live_phone(ctx, companion["access_token"], device_id, "signedOut")
    phone = ctx["tmp"] / "phone"
    check_interrupted_sign_out(api, device_id, phone, phone / "sync" / "partial")

    # First run is cut off mid-file, the second resumes it and finishes.
    got = run_live_phone(ctx, companion["access_token"], device_id, "download")
    assert got["partialBytes"] > 0 and got["cutDownloaded"] == [], got
    assert sorted(got["downloaded"]) == sorted(planned), got
    assert got["heldBytes"] == sum(f["size_bytes"] for f in planned.values()), got
    uploads = {item["id"]: path.read_bytes() for item, path in zip(items, ctx["track_uploads"], strict=True)}
    android_offline_sync(ctx, playlist, planned, uploads)
    assert sorted(entry["mediaFileId"] for entry in got["vault"]) == sorted(planned)
    for entry in got["vault"]:
        plain = Path(entry["path"]).read_bytes()
        item_id = planned[entry["mediaFileId"]]["item_id"]
        assert plain == uploads[item_id], f"{entry['mediaFileId']} didn't decrypt to its original bytes"
    playing = api("GET", "/api/v1/admin/dashboard/now-playing")
    assert not any(row["device_name"] == "CarPlay and offline sync" for row in playing)
    device = next(d for d in api("GET", "/api/v1/offline/devices")["devices"] if d["device_id"] == device_id)
    assert device["held_files"] == len(titles) and device["reported_at"], device
    print(f"[ok] offline sync: {len(titles)} encrypted tracks downloaded from MinIO after a cut-off run "
          f"({got['partialBytes']} bytes resumed), decrypted to the uploaded bytes, holdings reported")

    before = library_bytes(api, ctx["library"]["id"])
    paths = {entry["mediaFileId"]: Path(entry["path"]) for entry in got["vault"]}
    check_vault_repair(ctx["tmp"] / "phone" / "vault", paths, planned, uploads,
                       lambda: run_live_phone(ctx, companion["access_token"], device_id, "repair"))
    device = next(row for row in api("GET", "/api/v1/offline/devices")["devices"] if row["device_id"] == device_id)
    assert device["held_files"] == len(planned)
    print("[ok] iOS sync: replaced a missing file and a truncated file byte for byte")
    assert library_bytes(api, ctx["library"]["id"]) == before, "iOS repair used worker media bytes"
    try:
        played = run_live_phone(ctx, companion["access_token"], device_id, "playback", items)
        for item in items:
            assert played[item["id"]]["range"] == uploads[item["id"]][1024:1088].hex()
        assert library_bytes(api, ctx["library"]["id"]) == before, "encrypted car playback used worker media bytes"
        print("[ok] CarPlay: encrypted MinIO and vault playback at "
              f"{[played[item['id']]['positionMs'] for item in items]} ms, "
              f"{played[items[0]['id']]['resumedMs']} ms after link expiry, zero worker media bytes")
    finally:
        check_paused_sync(ctx, device_id, companion["access_token"], playlist, rule, paths)


def check_paused_sync(ctx, device_id, token, playlist, rule, paths):
    api = ctx["api"]

    # Pausing the rule empties the plan; the next run removes the files and reports nothing held.
    api("PUT", f"/api/v1/offline/devices/{device_id}/rules/{rule['id']}", {
        "kind": "playlist", "target_id": playlist["id"], "item_count": 10, "enabled": False,
    })
    gone = run_live_phone(ctx, token, device_id, "removed")
    assert sorted(gone["removed"]) == sorted(paths) and gone["heldFiles"] == 0, gone
    assert not any(path.exists() for path in paths.values()), "removed files are still in the vault"
    device = next(d for d in api("GET", "/api/v1/offline/devices")["devices"] if d["device_id"] == device_id)
    assert device["held_files"] == 0, device
    print("[ok] offline sync: a paused rule removes the files and the report shows nothing held")

    # Settings -> Offline on a phone: the background switches drive the native sync, and "Sync
    # now" runs the native engine instead of the web layer's.
    pctx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900})
    pctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
        + f"localStorage.setItem('prism_offline_device_id', {json.dumps(device_id)});"
        + PHONE_SYNC_MOCK_SCRIPT
    )
    page = pctx.new_page()
    page.on("pageerror", lambda e: print(f"[phone:pageerror] {e}"))
    page.goto(ctx["base"], wait_until="networkidle")
    page.get_by_test_id("watch-tab").wait_for(timeout=15_000)
    go(page, "settings", "offline")
    calls = lambda: page.evaluate("() => window.__syncCalls")  # noqa: E731
    page.get_by_test_id("offline-background").wait_for()
    assert page.get_by_test_id("offline-background-wifi").count() == 0
    page.get_by_test_id("offline-background-toggle").click()
    page.get_by_test_id("offline-background-wifi").wait_for()
    first = calls()[-1]
    assert first["method"] == "configure" and first["args"]["enabled"] is True, first
    assert first["args"]["deviceId"] == device_id and first["args"]["wifiOnly"] is True, first
    assert first["args"]["chargingOnly"] is False and first["args"]["manifest"] == [], first
    page.get_by_test_id("offline-background-charging-toggle").click()
    wait_until(lambda: calls()[-1]["args"].get("chargingOnly") is True, 5, "charging only to be saved")
    assert calls()[-1]["args"]["enabled"] is True and calls()[-1]["args"]["wifiOnly"] is True
    detail = page.get_by_test_id("offline-background-enabled").inner_text()
    assert "Last synced 5 min ago" in detail, detail
    before = len(calls())
    page.get_by_test_id("offline-sync-now").click()
    wait_until(lambda: any(c["method"] == "runNow" for c in calls()[before:]), 5, "Sync now to run natively")
    assert not any(c["method"] == "configure" for c in calls()[before:]), calls()[before:]
    page.get_by_test_id("offline-sync-warning").wait_for()
    assert "isn't on encrypted S3" in page.get_by_test_id("offline-sync-warning").inner_text()
    shot(ctx, page, "offline-background", reveal=page.get_by_test_id("offline-background"))
    pctx.close()
    print("[ok] offline sync: Settings switches configure the phone's background sync; Sync now runs it natively")

    api("DELETE", f"/api/v1/offline/devices/{device_id}")
    api("DELETE", f"/api/v1/playlists/{playlist['id']}")


DIALOG = '[role="dialog"][aria-modal="true"][aria-labelledby]'

# A stand-in for the visual viewport, so a test can "open the keyboard" by shrinking it.
FAKE_VISUAL_VIEWPORT = """
(() => {
  const vv = new EventTarget();
  vv.height = window.innerHeight;
  vv.offsetTop = 0;
  Object.defineProperty(window, "visualViewport", { configurable: true, get: () => vv });
  window.__vv = vv;
})();
"""


def swipe(cdp, x, y0, dy, steps=8):
    """A one-finger drag down by `dy` px, as a phone would send it."""
    cdp.send("Input.dispatchTouchEvent", {"type": "touchStart", "touchPoints": [{"x": x, "y": y0}]})
    for i in range(1, steps + 1):
        cdp.send("Input.dispatchTouchEvent", {"type": "touchMove", "touchPoints": [{"x": x, "y": y0 + dy * i / steps}]})
    cdp.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})


def section_ux_fixes(ctx):
    api, base = ctx["api"], ctx["base"]
    phone = {"width": 390, "height": 844}
    uctx = ctx["browser"].new_context(viewport={"width": 1400, "height": 900}, has_touch=True)
    uctx.add_init_script(
        "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
        + FAKE_VISUAL_VIEWPORT
    )
    page = uctx.new_page()
    page.on("console", lambda m: print(f"[ux:{m.type}] {m.text}") if m.type == "error" else None)
    page.on("pageerror", lambda e: print(f"[ux:pageerror] {e}"))
    cdp = uctx.new_cdp_session(page)
    page.goto(base, wait_until="networkidle")
    page.get_by_test_id("watch-tab").wait_for(timeout=15_000)

    # ---- Dialogs are bottom flyouts on phones ----
    page.set_viewport_size(phone)
    dialog = page.locator(DIALOG)

    def open_join():
        page.get_by_test_id("join-watch-party-open").click()
        dialog.wait_for(timeout=5000)
        page.wait_for_timeout(350)  # the entrance animation

    open_join()
    style = dialog.evaluate("""el => {
        const cs = getComputedStyle(el), r = el.getBoundingClientRect();
        return { border: cs.borderTopWidth, ring: cs.boxShadow, top: r.top, bottom: r.bottom, height: r.height,
                 grabber: !!el.querySelector('[aria-hidden="true"].rounded-full') };
    }""")
    assert style["border"] == "0px", style
    assert style["grabber"], style
    assert abs(style["bottom"] - phone["height"]) <= 1, f"flyout not on the bottom edge: {style}"
    assert style["height"] < phone["height"] / 2, f"short flyout should shrink-wrap: {style}"
    if os.environ.get("PRISM_P5_SHOTS"):
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(300)
            page.screenshot(path=str(Path(os.environ["PRISM_P5_SHOTS"]) / f"p5-phone-flyout-{scheme}.png"))
        page.emulate_media(color_scheme="light")
    # A short drag springs back; a long one closes.
    swipe(cdp, 195, style["top"] + 12, 30)
    page.wait_for_timeout(400)
    assert dialog.count() == 1, "a short drag closed the flyout"
    swipe(cdp, 195, style["top"] + 12, 320)
    dialog.wait_for(state="detached", timeout=3000)
    # A tap on the backdrop closes it too.
    open_join()
    page.touchscreen.tap(195, 60)
    dialog.wait_for(state="detached", timeout=3000)

    # The on-screen keyboard: the flyout moves up to sit just above it.
    open_join()
    page.evaluate("() => { window.__vv.height = window.innerHeight - 300; window.__vv.dispatchEvent(new Event('resize')); }")
    page.wait_for_timeout(200)
    placed = dialog.evaluate("el => ({ bottom: el.getBoundingClientRect().bottom, overlay: el.parentElement.style.bottom })")
    assert placed["overlay"] == "300px", placed
    assert abs(placed["bottom"] - (phone["height"] - 300)) <= 1, f"flyout not above the keyboard: {placed}"
    page.evaluate("() => { window.__vv.height = window.innerHeight; window.__vv.dispatchEvent(new Event('resize')); }")
    page.keyboard.press("Escape")
    dialog.wait_for(state="detached", timeout=3000)
    print("[ok] Phone dialogs: borderless bottom flyout with a grabber, shrink-wrapped; swipe down and backdrop tap close it; it sits above the keyboard")

    # A long form keeps its edits: no backdrop or swipe dismissal, Escape still closes.
    page.set_viewport_size({"width": 1400, "height": 900})
    go(page, "admin", "users")
    page.get_by_test_id("admin-add-user").click()
    dialog.wait_for(timeout=5000)
    page.mouse.click(10, 10)
    page.wait_for_timeout(300)
    assert dialog.count() == 1, "a backdrop click closed the Add user form"
    page.set_viewport_size(phone)
    page.wait_for_timeout(300)
    assert dialog.evaluate("el => el.querySelector('.rounded-full[aria-hidden]') === null"), "the long form shows a grabber"
    top = dialog.bounding_box()["y"]
    swipe(cdp, 195, top + 30, 320)
    page.wait_for_timeout(500)
    assert dialog.count() == 1, "a swipe closed the Add user form"
    page.keyboard.press("Escape")
    dialog.wait_for(state="detached", timeout=3000)
    print("[ok] Add user (a long form) ignores backdrop clicks and swipes; Escape closes it")

    # ---- Read on phones: long titles get two lines ----
    page.set_viewport_size({"width": 1400, "height": 900})
    wait_until(lambda: any(b["title"] == LONG_BOOK for b in api("GET", "/api/v1/read/home")["all_books"]), 60, "the long-titled EPUB")
    go(page, "read")
    page.set_viewport_size(phone)
    title = page.get_by_test_id(f"book-card-{LONG_BOOK}").first.locator(".line-clamp-2")
    title.wait_for(timeout=10_000)
    lines = title.evaluate("el => { const cs = getComputedStyle(el); return { clamp: cs.webkitLineClamp, lines: Math.round(el.getBoundingClientRect().height / parseFloat(cs.lineHeight)) }; }")
    assert lines == {"clamp": "2", "lines": 2}, f"phone book title should wrap to two lines: {lines}"
    shot(ctx, page, "read-two-line-titles", phone=False)
    print("[ok] Read on phones: a long book title wraps to two lines on its card")

    # ---- Now Playing on phones: Cast shares the row with Sleep; selects have no fill ----
    album, artist, titles = ALBUM

    def tracks():
        return {t["title"]: t for t in api("GET", "/api/v1/listen/items?kind=track")}

    if not all(t in tracks() for t in titles):
        import_files(ctx["admin_page"], ctx["track_uploads"])
        wait_until(lambda: all(t in tracks() for t in titles), 90, "encrypted tracks to be catalogued")
    page.set_viewport_size({"width": 1400, "height": 900})
    go(page, "listen", "music")
    page.get_by_test_id(f"track-row-{titles[0]}").get_by_role("button", name=f"Play {titles[0]}").click()
    page.get_by_test_id("mini-player").wait_for(timeout=10_000)
    page.set_viewport_size(phone)
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-sheet").wait_for(timeout=5000)
    page.wait_for_timeout(400)
    cast, sleep = page.get_by_test_id("chromecast-btn").bounding_box(), page.get_by_test_id("sleep-timer-btn").bounding_box()
    assert abs(cast["y"] - sleep["y"]) < 6, f"Cast on its own row: cast {cast} sleep {sleep}"
    fill = page.get_by_test_id("audio-speed-select").evaluate("el => getComputedStyle(el).backgroundColor")
    assert fill == "rgba(0, 0, 0, 0)", f"speed select has a fill: {fill}"
    shot(ctx, page, "now-playing-row", phone=False)
    # Phones show Now Playing full-screen; it closes from its top.
    page.get_by_test_id("now-playing-collapse").click()
    print("[ok] Phone Now Playing: Cast sits on the row with Sleep; the selects have no fill over the artwork tint")

    # ---- Dashboard: a book in Now playing; Time played has a unit ----
    book = next(b for b in api("GET", "/api/v1/read/home")["all_books"] if b["title"] == LONG_BOOK)
    api("PUT", f"/api/v1/progress/{book['id']}", {
        "position_ms": 0, "percent_complete": 0.37, "playback_rate": 1, "completed": False,
        "selected_audio_stream": None, "selected_subtitle_stream": None,
    })
    page.set_viewport_size({"width": 1400, "height": 900})
    go(page, "admin", "dashboard")
    row = page.get_by_test_id(f"now-playing-{LONG_BOOK}")
    row.wait_for(timeout=15_000)
    text = row.inner_text()
    assert "37%" in text and "0:00" not in text, f"book row should show how far in, not a clock: {text!r}"
    assert row.locator("svg.lucide-book-open").count() == 1, "book row should have a book icon"
    track_row = page.get_by_test_id(f"now-playing-{titles[0]}")
    if track_row.count():
        assert track_row.locator("svg.lucide-film").count() == 0, "a track got the film icon"
    played = page.get_by_test_id("tile-played-value").inner_text().strip()
    assert any(played.endswith(unit) for unit in (" s", " min", " h")), f"Time played without a unit: {played!r}"
    if played == "0 min":
        # No made-up scale over an empty range: just the baseline and a note.
        page.get_by_test_id("chart-plays-empty").wait_for(timeout=5000)
        labels = page.get_by_test_id("chart-plays").locator('svg text[text-anchor="end"]').evaluate_all("els => els.map(e => e.textContent)")
        assert labels == ["0"], f"empty chart still has a scale: {labels}"
    shot(ctx, page, "dashboard-now-playing", reveal=row)
    print(f"[ok] Dashboard: the book plays as '37%' with a book icon (no 0:00); Time played reads {played!r}")
    uctx.close()


def section_search_and_trickplay(ctx):
    """Global search with keyboard navigation + trickplay seek-bar sprite previews."""
    print("=== search_and_trickplay ===")
    api = ctx["api"]
    page = ctx["admin_page"]
    page.set_viewport_size({"width": 1400, "height": 900})

    # Ensure both the local movie (with trickplay) and the long-titled book are catalogued.
    movie = wait_until(
        lambda: next((m for m in api("GET", "/api/v1/watch/home")["recent_movies"] if m["title"] == "Comet Trail"), None),
        60,
        "Comet Trail movie",
    )
    wait_until(
        lambda: any(b["title"] == LONG_BOOK for b in api("GET", "/api/v1/read/home")["all_books"]),
        60,
        "long-titled book",
    )
    wait_until(
        lambda: api("GET", f"/api/v1/items/{movie['id']}").get("trickplay_vtt_artifact_id"),
        60,
        "Comet Trail trickplay VTT",
    )

    go(page, "watch")
    # Press `/` to open global search via keyboard shortcut.
    page.locator("body").click(position={"x": 10, "y": 10})
    page.keyboard.press("/")
    dlg = page.get_by_test_id("global-search-dialog")
    dlg.wait_for(timeout=5000)
    inp = page.get_by_test_id("global-search-input")

    # Broad query returns results across Watch and Read; ArrowDown moves keyboard selection.
    inp.fill("e")
    page.get_by_test_id("search-group-watch").wait_for(timeout=10_000)
    page.get_by_test_id("search-group-read").wait_for(timeout=10_000)
    options = dlg.locator('[role="option"]')
    assert options.count() >= 2, f"expected >=2 cross-mode search hits, got {options.count()}"
    assert options.nth(0).get_attribute("aria-selected") == "true"
    inp.press("ArrowDown")
    assert options.nth(1).get_attribute("aria-selected") == "true"
    shot(ctx, page, "global-search")

    # Scope filter restricts to Read only.
    page.get_by_test_id("search-tab-read").click()
    page.wait_for_timeout(200)
    assert page.get_by_test_id("search-group-watch").count() == 0
    page.get_by_test_id("search-group-read").wait_for(timeout=5000)
    page.get_by_test_id("search-tab-all").click()

    # Search for Comet Trail and press Enter to open its detail page.
    inp.fill("Comet")
    hit = dlg.locator('[role="option"][data-title="Comet Trail"]').first
    hit.wait_for(timeout=10_000)
    wait_until(lambda: hit.get_attribute("aria-selected") == "true", 5, "Comet Trail selected")
    inp.press("Enter")
    dlg.wait_for(state="detached", timeout=5000)
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    assert page.get_by_test_id("detail-title").inner_text().strip() == "Comet Trail"
    print("[ok] Global search: `/` opens dialog, results group across Watch/Read, ArrowDown + Enter opens Comet Trail")

    # Play Comet Trail and verify trickplay seek-bar sprite previews + click-to-seek.
    detail = api("GET", f"/api/v1/items/{movie['id']}")
    sprite_path = f"/api/v1/artifacts/{detail['trickplay_sprite_artifact_id']}"
    vtt_path = f"/api/v1/artifacts/{detail['trickplay_vtt_artifact_id']}"
    previews = []

    def observe_preview(response):
        url = urlsplit(response.url)
        if url.path in (sprite_path, vtt_path):
            authorized = response.request.headers.get("authorization", "").startswith("Bearer ")
            private = response.headers.get("cache-control") == "private, no-store"
            previews.append((url.path, response.status, authorized, private, not url.query))

    page.on("response", observe_preview)
    page.get_by_test_id("detail-play-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    scrub = page.get_by_test_id("trickplay-scrub")
    scrub.wait_for(timeout=15_000)
    page.wait_for_function(
        "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && Number.isFinite(v.duration) && v.duration > 0; }",
        timeout=15_000,
    )
    box = scrub.bounding_box()
    assert box and box["width"] > 100, f"unexpected scrub box: {box}"

    page.mouse.move(box["x"] + box["width"] * 0.15, box["y"] + box["height"] / 2)
    preview = page.get_by_test_id("trickplay-preview")
    preview.wait_for(timeout=5000)
    sprite_url = decoded_preview_url(page)
    page.remove_listener("response", observe_preview)
    assert set(previews) == {(path, 200, True, True, True) for path in (sprite_path, vtt_path)}, previews
    xywh_early = preview.get_attribute("data-xywh")
    assert xywh_early and xywh_early.endswith(",160,90"), f"unexpected early trickplay xywh: {xywh_early}"

    page.mouse.move(box["x"] + box["width"] * 0.80, box["y"] + box["height"] / 2)
    page.wait_for_timeout(150)
    xywh_late = preview.get_attribute("data-xywh")
    assert xywh_late and xywh_late != xywh_early, f"expected different sprite frame at 80% vs 15%: {xywh_early} vs {xywh_late}"
    if os.environ.get("PRISM_P5_SHOTS"):
        page.emulate_media(color_scheme="dark")
        page.wait_for_timeout(150)
        page.screenshot(path=str(Path(os.environ["PRISM_P5_SHOTS"]) / "p5-desktop-trickplay-preview-dark.png"))

    # Click at 60% on the preview bar -> seeks the video element.
    page.mouse.click(box["x"] + box["width"] * 0.60, box["y"] + box["height"] / 2)
    page.wait_for_timeout(300)
    cur = page.get_by_test_id("prism-video-element").evaluate("v => ({ t: v.currentTime, d: v.duration })")
    assert cur["t"] > cur["d"] * 0.35, f"expected seek near 60%, got {cur}"
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=5000)
    assert_preview_released(page, sprite_url)
    page.route("**" + sprite_path, lambda route: route.fulfill(status=404), times=1)
    with page.expect_response(lambda response: urlsplit(response.url).path == sprite_path) as denied:
        page.get_by_test_id("detail-play-btn").click()
    assert denied.value.status == 404
    video = page.get_by_test_id("prism-video-element")
    video.wait_for(timeout=10_000)
    start = video.evaluate("node => node.currentTime")
    page.wait_for_function("""start => {
        const video = document.querySelector('[data-testid="prism-video-element"]');
        return video && !video.paused && video.currentTime > start + 0.15;
    }""", arg=start, timeout=10_000)
    # The timeline still previews the time when the sprite is unavailable.
    reveal_video_controls(page)
    bar = scrub.bounding_box()
    scrub.hover(position={"x": bar["width"] * 0.55, "y": bar["height"] / 2})
    bubble = page.get_by_test_id("trickplay-scrub-preview")
    bubble.wait_for(timeout=5000)
    assert bubble.inner_text().strip() == "0:04", "expected 0:04 at 55% of the eight-second clip"
    assert preview.count() == 0, "reopening after a denial reused the earlier sprite"
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=5000)
    print(f"[ok] Trickplay seek-bar previews: early={xywh_early}, late={xywh_late}, click sought to {cur['t']:.1f}s/{cur['d']:.1f}s; private JPEG decoded and released, video plays without denied preview")

    long_movie = wait_until(lambda: movie_by_title(api, "Chromatic Voyage"), 60, "two-hour movie")
    wait_until(lambda: api("GET", f"/api/v1/items/{long_movie['id']}").get("trickplay_vtt_artifact_id"), 60, "two-hour previews")
    go(page, "watch", "movies")
    page.get_by_test_id("media-card-Chromatic Voyage").click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    scrub.wait_for(timeout=15_000)
    page.wait_for_function("""() => document.querySelector('[data-testid="prism-video-element"]')?.duration === 7200""")
    box = scrub.bounding_box()
    target = (box["x"] + box["width"] * 0.98, box["y"] + box["height"] / 2)
    page.mouse.move(*target)
    preview.wait_for(timeout=5000)
    sprite_url = decoded_preview_url(page)
    assert preview.get_attribute("data-xywh") == "640,360,160,90"
    preview_rgb = preview.evaluate("""async (node, url) => {
        const image = new Image();
        image.src = url;
        await image.decode();
        const crop = node.dataset.xywh.split(',').map(Number);
        const context = document.createElement('canvas').getContext('2d');
        context.drawImage(image, ...crop, 0, 0, 1, 1);
        return Array.from(context.getImageData(0, 0, 1, 1).data.slice(0, 3));
    }""", sprite_url)
    assert preview_rgb[2] > 210, f"last preview must show the blue closing scene, got {preview_rgb}"
    page.mouse.click(*target)
    page.wait_for_function("""() => {
        const video = document.querySelector('[data-testid="prism-video-element"]');
        return video && !video.seeking && video.readyState >= 2 && Math.abs(video.currentTime - 7056) < 15;
    }""", timeout=10_000)
    frame_rgb = video.evaluate("""video => {
        const context = document.createElement('canvas').getContext('2d');
        context.drawImage(video, 0, 0, 1, 1);
        return Array.from(context.getImageData(0, 0, 1, 1).data.slice(0, 3));
    }""")
    assert frame_rgb[2] > 210, frame_rgb
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=5000)
    assert_preview_released(page, sprite_url)
    print(f"[ok] Two-hour movie at 98%: preview {preview_rgb}, decoded frame {frame_rgb}")


def section_up_next_and_audiobook_prefs(ctx):
    """Up Next episode countdown + per-book speed and skip-silence persistence."""
    print("=== up_next_and_audiobook_prefs ===")
    api = ctx["api"]
    page = ctx["admin_page"]
    page.set_viewport_size({"width": 1400, "height": 900})

    # Wait for the 2-episode TV show and both audiobooks to finish scanning.
    show = wait_until(
        lambda: next((s for s in api("GET", "/api/v1/watch/home")["recent_series"] if s["title"] == "Starbound"), None),
        60,
        "Starbound series",
    )
    seasons = wait_until(lambda: api("GET", f"/api/v1/items/{show['id']}/children"), 30, "Starbound seasons")
    episodes = wait_until(
        lambda: (eps := api("GET", f"/api/v1/items/{seasons[0]['id']}/children")) if len(api("GET", f"/api/v1/items/{seasons[0]['id']}/children")) >= 2 else None,
        30,
        "Starbound S01 episodes",
    )
    episodes = sorted(episodes, key=lambda e: e.get("episode_number") or 0)
    ep1, ep2 = episodes[0], episodes[1]

    # Put a credits marker on S01E01 at 1.5s so seeking into credits triggers Up Next deterministically.
    api("PUT", f"/api/v1/items/{ep1['id']}/markers/credits", {
        "marker_type": "credits", "start_ms": 1500, "end_ms": 4000,
    })

    # Open Starbound show detail -> play S01E01 -> seek to credits -> verify Up Next overlay.
    go(page, "watch", "shows")
    page.get_by_test_id(f"media-card-{show['title']}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-title").wait_for(timeout=10_000)
    page.get_by_test_id("play-episode-S01E01").click()
    page.get_by_test_id("video-player-modal").wait_for(timeout=10_000)
    page.wait_for_function(
        "() => { const v = document.querySelector('[data-testid=\"prism-video-element\"]'); return v && Number.isFinite(v.duration) && v.duration > 0; }",
        timeout=15_000,
    )
    page.get_by_test_id("prism-video-element").evaluate("v => { v.pause(); v.currentTime = 2.0; v.dispatchEvent(new Event('timeupdate')); }")

    overlay = page.get_by_test_id("up-next-overlay")
    overlay.wait_for(timeout=8000)
    skip = page.get_by_test_id("skip-credits-btn")
    page.get_by_test_id("up-next-play-now").click(trial=True, timeout=3000)
    skip.click(trial=True, timeout=3000)
    panel = overlay.bounding_box()
    assert panel["y"] + panel["height"] <= skip.bounding_box()["y"], "Up Next covers Skip Credits"
    assert ep2["title"] in page.get_by_test_id("up-next-title").inner_text()
    assert "playing in" in (page.get_by_test_id("up-next-countdown").text_content() or "").lower()
    if os.environ.get("PRISM_P5_SHOTS"):
        page.emulate_media(color_scheme="dark")
        page.wait_for_timeout(200)
        page.screenshot(path=str(Path(os.environ["PRISM_P5_SHOTS"]) / "p5-desktop-up-next-dark.png"))

    # Play now transitions straight into S01E02.
    page.get_by_test_id("up-next-play-now").click()
    page.wait_for_function(
        f"() => document.querySelector('[data-testid=\"video-player-modal\"] h2')?.textContent?.trim() === {json.dumps(ep2['title'])}",
        timeout=10_000,
    )
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=5000)
    print(f"[ok] Up Next: credits marker showed countdown for {ep2['title']!r} and Play now transitioned seamlessly")

    # ---- Per-book playback speed and skip silence ----
    audiobooks = wait_until(
        lambda: (abs_list := api("GET", "/api/v1/listen/items?kind=audiobook")) if len(api("GET", "/api/v1/listen/items?kind=audiobook")) >= 2 else None,
        60,
        "two scanned audiobooks",
    )
    dune = next(a for a in audiobooks if "Dune" in a["title"])
    neuro = next(a for a in audiobooks if "Neuromancer" in a["title"])

    go(page, "listen")
    page.get_by_test_id("browse-tile-audiobooks").click()
    page.get_by_test_id(f"audio-card-{dune['title']}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("play-audiobook-btn").wait_for(timeout=10_000)
    page.get_by_test_id("play-audiobook-btn").click()
    page.get_by_test_id("mini-player").wait_for(timeout=10_000)
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("now-playing-sheet").wait_for(timeout=5000)

    # Set Dune to 1.75x and turn Skip silence on.
    page.get_by_test_id("audio-speed-select").select_option("1.75")
    skip_btn = page.get_by_test_id("skip-silence-btn")
    skip_btn.wait_for(timeout=5000)
    skip_btn.click()
    wait_until(lambda: skip_btn.get_attribute("aria-pressed") == "true", 5, "skip-silence pressed")
    wait_until(
        lambda: api("GET", f"/api/v1/items/{dune['id']}/prefs") == {"playback_rate": 1.75, "skip_silence": True},
        10,
        "Dune prefs persisted on worker",
    )
    shot(ctx, page, "audiobook-prefs")

    # Switch to Neuromancer: starts with default 1x and skip silence off; save 1.25x.
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("detail-back").click()
    page.get_by_test_id(f"audio-card-{neuro['title']}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("play-audiobook-btn").click()
    page.get_by_test_id("mini-player-expand").click()
    wait_until(lambda: page.get_by_test_id("audio-speed-select").input_value() == "1", 10, "Neuromancer default 1x")
    assert page.get_by_test_id("skip-silence-btn").get_attribute("aria-pressed") == "false"
    page.get_by_test_id("audio-speed-select").select_option("1.25")
    wait_until(
        lambda: api("GET", f"/api/v1/items/{neuro['id']}/prefs").get("playback_rate") == 1.25,
        10,
        "Neuromancer 1.25x persisted",
    )

    # Switch back to Dune: automatically restores 1.75x and skip silence ON!
    page.get_by_test_id("mini-player-expand").click()
    page.get_by_test_id("detail-back").click()
    page.get_by_test_id(f"audio-card-{dune['title']}").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("play-audiobook-btn").click()
    page.get_by_test_id("mini-player-expand").click()
    wait_until(lambda: page.get_by_test_id("audio-speed-select").input_value() == "1.75", 10, "Dune restored 1.75x")
    wait_until(lambda: page.get_by_test_id("skip-silence-btn").get_attribute("aria-pressed") == "true", 10, "Dune restored skip silence")
    page.get_by_test_id("mini-player-expand").click()
    # At its end the book is loaded again, ready to be replayed. The next section counts bytes.
    pause = page.get_by_test_id("mini-player").get_by_role("button", name="Pause", exact=True)
    if pause.count():
        pause.click()
    print("[ok] Per-book prefs: Dune restored 1.75x + skip silence ON while Neuromancer kept 1.25x + skip silence OFF")


def section_s3_fallback(ctx):
    api = ctx["api"]
    movie = ensure_encrypted_movie(ctx)
    title = ALBUM[2][0]
    track = encrypted_tracks(ctx)[title]
    member = api("POST", "/api/v1/admin/users", {
        "username": "listener", "display_name": "Listener", "password": ADMIN_PASSWORD,
        "is_admin": False, "content_rating_limit": None, "max_bitrate_bps": None,
    })
    grants = f"/api/v1/admin/users/{member['id']}/permissions"
    api("PUT", grants, {"permissions": [{
        "library_id": ctx["library"]["id"], "access_level": "read", "can_delete": False, "can_download": False,
    }]})
    browser = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    page = browser.new_page()
    page.goto(ctx["base"], wait_until="networkidle")
    page.get_by_test_id("auth-username").fill(member["username"])
    page.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
    page.get_by_test_id("auth-submit").click()
    page.get_by_test_id("watch-tab").wait_for()
    token = page.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1')).accessToken")
    page.close()

    def play(mode, audio=False):
        item = track if audio else movie
        original = ctx["track_uploads"][0] if audio else ctx["video_upload"]
        file = api("GET", f"/api/v1/items/{item['id']}")["files"][0]
        assert file["is_encrypted_s3"]
        if not audio:
            api("PUT", f"/api/v1/progress/{item['id']}", {"position_ms": 5250, "percent_complete": 0.2625}, token=token)
        page = browser.new_page()
        page.set_default_timeout(18_000 if mode == "stall" else 12_000)
        sessions, streams, storage, held = [], [], [], []
        failed = []

        def observe(response):
            path = urlsplit(response.url).path
            if path == "/api/v1/playback/session":
                sessions.append((response.status, response.request.post_data_json))
            if path.startswith(("/api/v1/stream/", "/api/v1/transcode/")):
                streams.append((response.status, path))

        def bucket(route):
            response = route.fetch()
            storage.append(response.status)
            if mode in ("hold", "stall"):
                held.append(route)
            elif mode == "forbidden":
                route.fulfill(status=403, headers={"access-control-allow-origin": "*"}, body="Forbidden")
            elif mode == "corrupt":
                body = bytearray(response.body())
                body[-1] ^= 1
                route.fulfill(response=response, body=bytes(body))
            elif mode == "direct":
                route.fulfill(response=response)
            else:
                if mode == "revoked":
                    api("PUT", grants, {"permissions": []})
                route.fulfill(response=response, headers={**response.headers, "access-control-allow-origin": "https://other.invalid"})

        page.on("response", observe)
        page.on("requestfailed", lambda req: failed.append(req) if urlsplit(req.url).port == ctx["minio_port"] else None)
        page.route(f"http://127.0.0.1:{ctx['minio_port']}/**", bucket)
        # Near the end of a song the player opens the next one, which would add bytes and sessions here.
        page.route("**/api/v1/playback/session", lambda route: route.continue_()
                   if route.request.post_data_json["item_id"] == item["id"] else route.abort())
        page.goto(ctx["base"], wait_until="networkidle")
        before = library_bytes(api, ctx["library"]["id"])
        if audio:
            go(page, "listen", "music")
            page.get_by_test_id(f"track-row-{title}").get_by_role("button", name=f"Play {title}").click()
        else:
            go(page, "watch", "movies")
            page.get_by_test_id(f"media-card-{ENC_TITLE}").first.click(position={"x": 20, "y": 20})
            page.get_by_test_id("detail-play-btn").click()
        element = page.get_by_test_id("prism-audio-element" if audio else "prism-video-element")
        if mode == "hold":
            with page.expect_event("requestfailed", predicate=lambda req: urlsplit(req.url).port == ctx["minio_port"]):
                wait_until(lambda: page.wait_for_timeout(30) or held, 5, "pending bucket response")
                page.get_by_test_id("close-player-btn").click()
            held[0].abort()
            page.get_by_test_id("video-player-modal").wait_for(state="hidden")
        elif mode in ("forbidden", "corrupt", "revoked"):
            alert = page.get_by_test_id("video-player-modal").get_by_role("alert")
            alert.wait_for()
            assert alert.inner_text().strip()
            if mode == "forbidden":
                assert "403" in alert.inner_text()
            if mode == "corrupt":
                assert "verify the encrypted media" in alert.inner_text(), alert.inner_text()
        else:
            page.wait_for_function("""audio => {
                const media = document.querySelector(audio ? '[data-testid=prism-audio-element]' : '[data-testid=prism-video-element]');
                return media && !media.paused && media.readyState >= 2 && media.currentTime > (audio ? 0.2 : 5.35)
                    && (audio || media.videoWidth === 320);
            }""", arg=audio)
            assert element.evaluate("media => media.src.startsWith('blob:')") == (mode == "direct")
            element.evaluate("media => { media.pause(); media.currentTime = 13.4; }")
            page.wait_for_function("media => !media.seeking && media.readyState >= 2 && Math.abs(media.currentTime - 13.4) < 0.1",
                                   arg=element.element_handle())
            if mode == "stall":
                assert len(held) == 1 and failed == [held[0].request], "stalled bucket read wasn't aborted"
                held[0].abort()
            if mode in ("cors", "stall"):
                # The player's private link. The bytes below show it is the right file.
                assert streams and all(status == 206 and path.startswith("/api/v1/stream/") and "/native/" in path
                                       for status, path in streams), [status for status, _ in streams]
                sample = element.evaluate("""async media => {
                    const result = await fetch(media.src, {headers:{Range:'bytes=12345-12408'}});
                    return result.status === 206 ? Array.from(new Uint8Array(await result.arrayBuffer())) : [];
                }""")
                assert bytes(sample) == original.read_bytes()[12345:12409]
        assert storage == [200], storage
        assert sessions[0][0] == 200 and sessions[0][1]["capabilities"]["supports_s3_direct_decrypt"]
        if not audio:
            assert sessions[0][1]["start_position_ms"] == 5250, sessions
        if mode in ("cors", "stall", "revoked"):
            assert len(sessions) == 2, sessions
            first = sessions[0][1]
            assert sessions[1] == (403 if mode == "revoked" else 200, {
                **first, "media_file_id": file["id"],
                "capabilities": {**first["capabilities"], "supports_s3_direct_decrypt": False},
            }), sessions
        else:
            assert len(sessions) == 1, sessions
        served = library_bytes(api, ctx["library"]["id"]) - before
        if mode in ("cors", "stall"):
            assert served >= 64, served
        else:
            assert not streams and served == 0, (streams, served)
        assert stored_file_keys(page) == 0
        print(f"[ok] {item['title']} {mode}: sessions {[status for status, _ in sessions]}, worker media bytes {served}")
        page.close()

    for audio in (False, True):
        play("direct", audio)
        play("cors", audio)
        play("stall", audio)
    for mode in ("forbidden", "corrupt", "hold", "revoked"):
        play(mode)
    browser.close()


def range_movie(folder):
    title = "Sunlit Range"
    movie = folder / f"{title} (2024) {{tmdb-77718}}.webm"
    subprocess.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
        "testsrc2=duration=80:size=640x360:rate=24", "-f", "lavfi", "-i", "sine=frequency=660:duration=80",
        "-c:v", "libvpx-vp9", "-g", "48", "-b:v", "1800k", "-deadline", "realtime", "-cpu-used", "8",
        "-c:a", "libopus", "-b:a", "64k", str(movie),
    ], check=True)
    return title, movie


def interrupted_ranges(page, storage_url, source, movie):
    """Exercise the open service worker stream independently of the decoder's own retries."""
    modes = ("reset", "short", "busy", "offline", "corrupt", "missing", "corrupt-retry", "stall")
    for index, mode in enumerate(modes):
        # Outside the start and seek buffers. Each sample needs a fresh authenticated chunk.
        chunk = 110 + index
        start = chunk * 65536 + 17
        first = 64 + chunk * 65552
        target = f"bytes={first}-{first + 65551}"
        attempts, held = [], []

        def intercept(route):
            if route.request.headers.get("range") != target:
                return route.continue_()
            attempts.append(mode)
            if mode == "stall" and len(attempts) == 1:
                held.append(route)
                return
            if mode == "offline" or (mode in ("reset", "corrupt-retry") and len(attempts) == 1):
                return route.abort("connectionreset")
            if len(attempts) == 1 or mode == "corrupt-retry":
                if mode in ("busy", "missing"):
                    return route.fulfill(status=503 if mode == "busy" else 404,
                                         headers={"access-control-allow-origin": "*"}, body="Unavailable")
                response = route.fetch()
                assert response.status == 206
                data = bytearray(response.body())
                if mode == "short":
                    del data[-128:]
                else:
                    data[-1] ^= 1
                return route.fulfill(response=response, body=bytes(data),
                                     headers={**response.headers, "content-length": str(len(data))})
            route.continue_()

        page.route(storage_url, intercept)
        try:
            result = page.evaluate("""async ([url, start]) => {
                try {
                    const response = await fetch(url, {headers: {Range: `bytes=${start}-${start + 127}`}});
                    return Array.from(new Uint8Array(await response.arrayBuffer()));
                } catch {
                    return null;
                }
            }""", [source, start])
        finally:
            page.unroute(storage_url, intercept)
            for route in held:
                route.abort()
        if mode in ("reset", "short", "busy", "stall"):
            with movie.open("rb") as original:
                original.seek(start)
                assert result and bytes(result) == original.read(128), (mode, len(attempts))
        else:
            assert result is None, mode
        assert len(attempts) == (1 if mode in ("corrupt", "missing") else 2), (mode, len(attempts))
        print(f"[ok] Open stream {mode}: {len(attempts)} storage request(s), {len(result or [])} verified bytes")


def section_s3_ranges(ctx):
    api = ctx["api"]
    title, movie = range_movie(ctx["tmp"])
    track = ctx["tmp"] / "01 - Long Arc.mp3"
    subprocess.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "sine=frequency=480:duration=320",
        "-c:a", "libmp3lame", "-b:a", "256k", "-metadata", "title=Long Arc", "-metadata", "artist=Solar Winds",
        "-metadata", "album=Sunlit Range", str(track),
    ], check=True)
    import_files(ctx["admin_page"], [movie, track])
    encrypted = wait_until(lambda: movie_by_title(api, title), 60, "encrypted range movie")
    browser = ctx["browser"].new_context(viewport={"width": 1280, "height": 800})
    auth_script = "localStorage.setItem('prism_session_v1', " + json.dumps(json.dumps(ctx["session"])) + ");"
    browser.add_init_script(auth_script)
    page = browser.new_page()
    page.set_default_timeout(15_000)
    reads, streams, renewals, sessions, links = [], [], [], [], []

    def observe(response):
        url = urlsplit(response.url)
        if url.port == ctx["minio_port"] and response.request.method == "GET":
            reads.append((response.status, response.headers.get("content-range"), int(response.headers["content-length"])))
            links.append(response.url)
        if url.path == "/api/v1/playback/session":
            sessions.append(response.request.post_data_json["capabilities"]["supports_s3_direct_decrypt"])
        if url.path.startswith(("/api/v1/stream/", "/api/v1/transcode/")):
            streams.append(response.status)
        if url.path.endswith("/renew"):
            renewals.append(response.status)

    page.on("response", observe)
    page.goto(ctx["base"], wait_until="networkidle")
    before = library_bytes(api, ctx["library"]["id"])
    go(page, "watch", "movies")
    page.get_by_test_id(f"media-card-{title}").first.click(position={"x": 20, "y": 20})
    started = time.monotonic()
    page.get_by_test_id("detail-play-btn").click()
    video = page.get_by_test_id("prism-video-element")
    page.wait_for_function("media => !media.paused && media.readyState >= 2 && media.videoWidth === 640 && media.currentTime > 0",
                           arg=video.element_handle())
    source = video.evaluate("media => { media.pause(); return media.src; }")
    size = movie.stat().st_size
    first = sum(entry[2] for entry in reads)
    print(f"[measure] First frame in {time.monotonic()-started:.3f}s: {first} MinIO bytes across {len(reads)} reads for {size} plain bytes")
    assert 0 < first < size // 2, reads
    assert all(status == 206 and span and length <= 1024 * 1024 for status, span, length in reads), reads
    assert urlsplit(source).path.startswith("/prism-media/") and not urlsplit(source).query
    assert len(urlsplit(source).path.split("/")[-1]) == 36 and stored_file_keys(page) == 0
    assert page.evaluate("async url => (await fetch(url, { method: 'HEAD' })).headers.get('Content-Length')", source) == str(size)
    sample = page.evaluate("""async url => {
        const response = await fetch(url, {headers: {Range: 'bytes=65518-65681'}});
        return [response.status, response.headers.get('Content-Range'), response.headers.get('Cache-Control'),
                Array.from(new Uint8Array(await response.arrayBuffer()))];
    }""", source)
    assert sample[:3] == [206, f"bytes 65518-65681/{size}", "no-store"]
    assert bytes(sample[3]) == movie.read_bytes()[65518:65682]
    status, mime, length, received = page.evaluate("""async url => {
        const response = await fetch(url);
        const reader = response.body.getReader();
        const {value} = await reader.read();
        await reader.cancel();
        return [response.status, response.headers.get('Content-Type'), response.headers.get('Content-Length'), value.length];
    }""", source)
    assert (status, mime, length) == (200, "video/webm", str(size)) and 0 < received <= 512 * 1024
    assert page.evaluate("async url => (await fetch(url, {headers: {Range: 'bytes=999999999-'}})).status", source) == 416
    other = browser.new_page()
    other.goto(ctx["base"], wait_until="networkidle")
    assert other.evaluate("async url => (await fetch(url)).status", source) == 410
    other.close()
    print("[ok] Cross-chunk sample matched, HEAD and 416 correct, another tab received 410")
    page.wait_for_timeout(max(0, (12 - (time.monotonic() - started)) * 1000))
    old_link = links[0]
    seek_time = time.monotonic()
    video.evaluate("media => { media.currentTime = 68.25; }")
    page.wait_for_function("media => !media.seeking && media.readyState >= 2 && Math.abs(media.currentTime - 68.25) < 0.1",
                           arg=video.element_handle())
    assert video.evaluate("media => media.src") == source
    assert renewals == [200] and links[-1] != old_link, (renewals, reads)
    assert any(int(span.split()[1].split('-')[0]) > 0.75 * size for _, span, _ in reads), reads
    assert all(status == 206 and span and length <= 1024 * 1024 for status, span, length in reads), reads
    print(f"[ok] Sought to 68.25s in {time.monotonic()-seek_time:.3f}s after expiry with one renewal, largest read {max(r[2] for r in reads)} bytes")
    held = []
    storage_url = f"http://127.0.0.1:{ctx['minio_port']}/**"
    interrupted_ranges(page, storage_url, source, movie)
    page.route(storage_url, lambda route: held.append(route))
    page.evaluate("""url => { window.late = fetch(url, {headers: {Range: 'bytes=6000000-6000100'}})
        .then(result => result.arrayBuffer()).then(() => true, () => false); }""", source)
    wait_until(lambda: page.wait_for_timeout(20) or held, 5, "held range")
    with page.expect_event("requestfailed", predicate=lambda req: urlsplit(req.url).port == ctx["minio_port"]):
        page.get_by_test_id("close-player-btn").click()
    for route in held:
        route.abort()
    page.unroute(storage_url)
    assert not page.evaluate("() => window.late")
    assert page.evaluate("async url => (await fetch(url)).status", source) == 410
    assert sessions == [True] and stored_file_keys(page) == 0
    print("[ok] Closing cancelled the held S3 request and invalidated the movie URL")
    page.reload(wait_until="networkidle")
    reads.clear()
    go(page, "listen", "music")
    page.get_by_test_id("track-row-Long Arc").get_by_role("button", name="Play Long Arc").click()
    audio = page.get_by_test_id("prism-audio-element")
    page.wait_for_function("media => !media.paused && media.readyState >= 2 && media.currentTime > 0", arg=audio.element_handle())
    first_audio = sum(entry[2] for entry in reads)
    assert 0 < first_audio < track.stat().st_size // 2, reads
    seek_reads = []

    def lose_audio_range(route):
        span = route.request.headers.get("range", "")
        if span and int(span.split("=")[1].split("-")[0]) > 0.7 * track.stat().st_size:
            seek_reads.append(span)
            if len(seek_reads) == 1:
                return route.abort("connectionreset")
        route.continue_()

    page.route(storage_url, lose_audio_range)
    audio.evaluate("media => { media.pause(); media.currentTime = 280.5; }")
    page.wait_for_function("media => !media.seeking && media.readyState >= 2 && Math.abs(media.currentTime - 280.5) < 0.1",
                           arg=audio.element_handle())
    assert all(status == 206 and span and length <= 1024 * 1024 for status, span, length in reads), reads
    page.unroute(storage_url, lose_audio_range)
    assert len(seek_reads) >= 2 and seek_reads[0] == seek_reads[1], seek_reads
    assert audio.evaluate("a => a.paused && !a.error")
    assert sessions == [True, True] and stored_file_keys(page) == 0
    assert not streams and library_bytes(api, ctx["library"]["id"]) == before
    print(f"[ok] Audio started after {first_audio} bytes, sought to 280.5s. Zero worker media bytes for Watch and Listen")
    browser.close()
    cast_without_service_workers(ctx, encrypted, small=False)

    def failure(mode):
        browser = ctx["browser"].new_context(viewport={"width": 1280, "height": 800},
                                              service_workers="block" if mode == "blocked" else "allow")
        browser.add_init_script(auth_script)
        page = browser.new_page()
        # The page waits five seconds for a service worker before it falls back. On a busy host
        # the rest has taken 19 more. These cases check the outcome, not the speed.
        page.set_default_timeout(60_000)
        for history in (reads, streams, renewals, sessions, links):
            history.clear()
        page.on("response", observe)
        stalled = []

        def intercept(route):
            assert route.request.headers.get("range") == "bytes=64-65615"
            response = route.fetch()
            assert response.status == 206
            if mode == "stall":
                stalled.append(route)
            elif mode == "cors":
                route.fulfill(response=response, headers={**response.headers, "access-control-allow-origin": "https://other.invalid"})
            elif mode == "corrupt":
                data = bytearray(response.body())
                data[-1] ^= 1
                route.fulfill(response=response, body=bytes(data))
            elif mode == "denied":
                route.fulfill(status=403, headers={"access-control-allow-origin": "*"}, body="Denied")
            else:
                raise AssertionError("Blocked service worker must not fetch the whole object")

        page.route(storage_url, intercept)
        page.goto(ctx["base"], wait_until="networkidle")
        go(page, "watch", "movies")
        page.get_by_test_id(f"media-card-{title}").first.click(position={"x": 20, "y": 20})
        page.get_by_test_id("detail-play-btn").click()
        if mode in ("blocked", "cors", "stall"):
            video = page.get_by_test_id("prism-video-element")
            page.wait_for_function("media => !media.paused && media.readyState >= 2 && media.videoWidth === 640 && media.currentTime > 0",
                                   arg=video.element_handle())
            assert sessions == [True, False] and streams and all(status == 206 for status in streams), (sessions, streams)
            if mode == "stall":
                assert len(stalled) == 1
                stalled[0].abort()
        else:
            alert = page.get_by_test_id("video-player-modal").get_by_role("alert")
            assert ("403" if mode == "denied" else "verify the encrypted media") in alert.inner_text()
            assert sessions == [True] and not streams, (sessions, streams)
        assert all(length <= 65552 for _, _, length in reads), reads
        print(f"[ok] Large movie {mode}: direct capabilities {sessions}, worker responses {streams}")
        browser.close()

    for mode in ("blocked", "cors", "stall", "denied", "corrupt"):
        failure(mode)


SECTIONS = [
    ("cast_receiver", section_cast_receiver),
    ("airplay", section_airplay),
    ("offline_sync", section_offline_sync),
    ("mpv_sidecars", section_mpv_sidecars),
    ("ux_fixes", section_ux_fixes),
    ("search_and_trickplay", section_search_and_trickplay),
    ("up_next_and_audiobook_prefs", section_up_next_and_audiobook_prefs),
    ("s3_fallback", section_s3_fallback),
    ("s3_ranges", section_s3_ranges),
]


# ---- Harness -----------------------------------------------------------------------------------


def main():
    worker_bin = ROOT / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit("build the worker first: cargo build --bin prism-worker")
    only = {s for s in os.environ.get("PRISM_P5_ONLY", "").split(",") if s}
    test_data_root = os.environ.get("PRISM_TEST_DATA_DIR")
    if test_data_root:
        Path(test_data_root).mkdir(parents=True, exist_ok=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p5-e2e-", dir=test_data_root))
    data_dir = tmp_dir / "worker-data"
    media_dir = tmp_dir / "media"
    upload_dir = tmp_dir / "to-upload"
    upload_dir.mkdir(parents=True)
    worker_log = tmp_dir / "worker.log"
    worker_proc = None
    minio_id = None
    log_fh = None
    ok = False
    try:
        video_upload, track_uploads = make_media(media_dir, upload_dir)
        if not only or "search_and_trickplay" in only:
            make_long_movie(media_dir)

        minio_id, minio_port = start_minio(tmp_dir)
        wait_until(
            lambda: sigv4_put_bucket_and_cors(f"127.0.0.1:{minio_port}", BUCKET, "prismminio", "prismminiosecret") or True,
            60, "MinIO to accept the bucket", interval_s=0.5,
        )

        port = pick_free_port()
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{port}"
        env["PRISM_PLAYBACK_LINK_TTL_SECS"] = "10"
        env.pop("PRISM_CAST_APP_ID", None)
        for svc in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "DEEZER", "ITUNES", "TVMAZE", "AUDIBLE", "LRCLIB"):
            env[f"PRISM_{svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        log_fh = open(worker_log, "wb")
        worker_proc = subprocess.Popen([str(worker_bin), "--data-dir", str(data_dir)], env=env, stdout=log_fh, stderr=subprocess.STDOUT)
        base = f"http://127.0.0.1:{port}"
        for _ in range(720):
            try:
                with urllib.request.urlopen(f"{base}/api/v1/info", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("prism-worker failed to start")

        api = Api(base)
        auth = api("POST", "/api/v1/auth/bootstrap", {
            "setup_token": None, "username": "admin", "display_name": "Admin",
            "password": ADMIN_PASSWORD, "worker_display_name": "Phase 5 E2E",
        })
        api.token = auth["access_token"]
        local_src = api("POST", "/api/v1/admin/sources", {
            "name": "Local Media", "driver_kind": "local_fs", "storage_connection_id": None, "encrypt_s3": False,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media_dir), "access_mode": "read_only",
            "watch_enabled": False,
        })
        conn = api("POST", "/api/v1/admin/storage-connections", {
            "name": "MinIO P5", "endpoint_url": f"http://127.0.0.1:{minio_port}", "presign_public_endpoint_url": None,
            "region": "us-east-1", "bucket": BUCKET, "path_style": True,
            "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
        })
        s3_src = api("POST", "/api/v1/admin/sources", {
            "name": "Encrypted S3", "driver_kind": "s3", "storage_connection_id": conn["id"], "encrypt_s3": True,
            "s3_filename_mode": "object_id", "root_path_or_prefix": "imports", "access_mode": "read_write",
            "watch_enabled": False,
        })
        library = api("POST", "/api/v1/admin/libraries", {
            "name": "Phase 5 Library", "content_type": "mixed", "description": None,
            "default_upload_source_id": s3_src["id"], "default_upload_subpath": None,
            "sources": [
                {"source_id": local_src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False},
                {"source_id": s3_src["id"], "priority": 1, "include_globs": [], "exclude_globs": [], "allow_uploads": True},
            ],
        })

        with sync_playwright() as p:
            browser = plain_start(p.chromium.launch(headless=True, args=["--disable-audio-output"]))
            bctx = browser.new_context(viewport={"width": 1400, "height": 900})
            page = bctx.new_page()
            page.on("console", lambda m: print(f"[admin:{m.type}] {m.text}") if m.type == "error" else None)
            page.goto(base, wait_until="networkidle")
            page.get_by_test_id("auth-username").fill("admin")
            page.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
            page.get_by_test_id("auth-submit").click()
            page.get_by_test_id("watch-tab").wait_for(timeout=15_000)
            session = page.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1'))")

            ctx = {
                "base": base, "api": api, "browser": browser, "admin_page": page, "tmp": tmp_dir,
                "session": session, "minio_port": minio_port, "library": library, "media_dir": media_dir,
                "video_upload": video_upload, "track_uploads": track_uploads,
            }
            for name, fn in SECTIONS:
                if only and name not in only:
                    continue
                print(f"=== {name} ===")
                fn(ctx)
            browser.close()
        ok = True
        print("PHASE 5 PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        if log_fh:
            log_fh.close()
        if minio_id:
            stop_minio(minio_id)
        if not ok and worker_log.exists():
            print("[debug] worker log tail:\n" + worker_log.read_bytes()[-6000:].decode(errors="replace"))
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 5 E2E worker and temp files cleaned up")


if __name__ == "__main__":
    main()
