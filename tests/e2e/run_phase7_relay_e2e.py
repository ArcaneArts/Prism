"""Exercise private HLS and direct encrypted S3 with a live linked relay."""

import hashlib
import hmac
import json
import os
import secrets
import signal
import subprocess
import sys
import time
import uuid
import zipfile
from contextlib import ExitStack, contextmanager
from http.client import IncompleteRead
from urllib.parse import urljoin, urlsplit
from urllib.request import Request, urlopen

sys.dont_write_bytecode = True

from player_ui import reveal_video_controls
from run_phase3_web_e2e import make_epub, make_pdf
from run_phase4_web_e2e import load_fixture_module, open_comic, wait_indicator
from run_phase5_web_e2e import import_files, library_bytes, movie_by_title, range_movie, stored_file_keys
from run_phase6_web_e2e import ADMIN_PASSWORD, ROOT, S3_BUCKET, Api, audio, go, listen_item, pick_free_port, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import (
    APPLE_HLS, FILM, VIDEO, add_subtitles, choose_captions, expect_captions, hear, make_subtitled_movie, on_macos, prepare,
    run_media_test, sign_in,
)
from run_phase7_listen_e2e import attach_listen_meter
from run_phase7_mpv_e2e import ADAPTER, BRIDGE, native_engine, subtitled_movie
from run_phase7_native_hls_e2e import decode
import run_phase7_players_e2e as players
from run_phase7_renewal_e2e import run as run_remote


@contextmanager
def relay(api):
    address = f"127.0.0.1:{pick_free_port()}"
    secret = secrets.token_hex(32)
    receiver = Api(f"http://{address}")
    process = subprocess.Popen([ROOT / "target/debug/prism-relay", "--bind", address],
                               env={**os.environ, "PRISM_RELAY_WORKER_SECRET": secret},
                               stdout=subprocess.DEVNULL)
    try:
        status, _, body = api("PUT", "/api/v1/admin/settings/relay", {
            "enabled": True, "relay_url": receiver.base, "worker_secret": secret, "connected": False,
        }, raw=True)
        assert status == 200 and secret.encode() not in body, status
        yield receiver
    finally:
        process.send_signal(signal.SIGINT)
        try:
            process.wait(timeout=60)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    assert process.returncode == 0, process.returncode


def linked_client(ctx, receiver):
    login = ctx["api"]("POST", "/api/v1/auth/login", {
        "username": "admin", "password": ADMIN_PASSWORD, "device_id": "tablet",
        "device_name": "Tablet", "platform": "web",
    })
    return connect(ctx, receiver, login["relay_linkage"]), login


def connect(ctx, receiver, linkage):
    return ctx["browser"].new_context(base_url=receiver.base, extra_http_headers={
        "X-Prism-Relay-Token": relay_token(receiver, linkage),
    })


def relay_token(receiver, linkage):
    wait_until(lambda: receiver("GET", "/_relay/health")["linked_devices"] >= 2, 12, "linkage sync")
    nonce = receiver("GET", "/_relay/challenge")["nonce_hex"]
    key = hashlib.sha256(linkage["linkage_key"].encode()).digest()
    proof = hmac.digest(key, bytes.fromhex(nonce), "sha256").hex()
    result = receiver("POST", "/_relay/auth", {
        "key_id": linkage["key_id"], "nonce_hex": nonce, "proof_hex": proof,
    })
    return result["relay_session_token"]


def relay_settings(*, enabled):
    settings = "/api/v1/admin/settings/relay"

    def configure(ctx, _item):
        api = ctx["api"]
        receiver = stack.enter_context(relay(api))
        client, login = linked_client(ctx, receiver)
        client.close()
        config = api("GET", settings)
        assert config["enabled"] and config["connected"] and not config.get("worker_secret")
        disable = {**config, "enabled": False}
        if enabled:
            api("POST", "/api/v1/admin/users", {
                "username": "member", "display_name": "Member", "password": ADMIN_PASSWORD, "is_admin": False,
            })
            member = api("POST", "/api/v1/auth/login", {
                "username": "member", "password": ADMIN_PASSWORD, "device_id": "member",
                "device_name": "Member", "platform": "web",
            })
            kids = api("POST", "/api/v1/me/profiles", {
                "name": "Kids", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
            })
            api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"]}, token=login["access_token"])
            for role, token in (("member", member["access_token"]), ("kids", login["access_token"])):
                assert api("GET", settings, token=token, raw=True)[0] == 403, role
                assert api("PUT", settings, disable, token=token, raw=True)[0] == 403, role
            assert api("GET", settings) == config
        else:
            api("PUT", settings, disable)
            wait_until(lambda: not receiver("GET", "/_relay/health")["worker_connected"], 8, "disconnect")
        return receiver, login

    def after_restart(ctx, saved):
        receiver, login = saved
        if enabled:
            headers = {
                "Authorization": "Bearer " + login["access_token"],
                "X-Prism-Relay-Token": relay_token(receiver, login["relay_linkage"]),
            }
            with urlopen(Request(receiver.base + "/api/v1/auth/me", headers=headers), timeout=60) as response:
                assert response.status == 200 and json.load(response)["id"] == login["user"]["id"]
        else:
            assert receiver("GET", "/api/v1/auth/me", raw=True)[0] == 503
        config = ctx["api"]("GET", settings)
        assert config["enabled"] is enabled and config["connected"] is enabled
        assert config["relay_url"] == receiver.base and not config.get("worker_secret")
        print(f"[ok] Worker restart preserved relay settings (enabled={enabled})")

    with ExitStack() as stack:
        run_media_test(fixture, prepare, configure, after_restart=after_restart)


def large_movie(media):
    path = movie(media, duration=70, size="1280x720", gop=48)
    assert path.stat().st_size > 33 * 1024 * 1024


def raw_ranges(ctx, item_id):
    api = ctx["api"]
    movie_path, = (ctx["worker_log"].parent / "media").rglob("*.mp4")
    size = movie_path.stat().st_size
    file, = api("GET", f"/api/v1/items/{item_id}")["files"]
    stream = "/api/v1/stream/" + file["id"]
    dashboard = "/api/v1/admin/dashboard?range=24h"
    with relay(api) as receiver:
        login = api("POST", "/api/v1/auth/login", {
            "username": "admin", "password": ADMIN_PASSWORD, "device_id": "range-reader",
            "device_name": "Range reader", "platform": "web",
        })
        headers = {
            "Authorization": "Bearer " + login["access_token"],
            "X-Prism-Relay-Token": relay_token(receiver, login["relay_linkage"]),
        }
        url = receiver.base + stream
        before = api("GET", dashboard)["relay_bytes"]
        with urlopen(Request(url, headers=headers, method="HEAD"), timeout=60) as response:
            assert response.status == 200 and int(response.headers["Content-Length"]) == size
            assert not response.read()
        assert api("GET", dashboard)["relay_bytes"] == before
        total = 0
        for spec, start, end in [(None, 0, size), ("123-34603013", 123, 34603014),
                                 ("-1350000", size - 1350000, size), (f"{size - 4321}-", size - 4321, size)]:
            selected = {**headers, "Range": f"bytes={spec}"} if spec else headers
            with urlopen(Request(url, headers=selected), timeout=60) as response, movie_path.open("rb") as original:
                assert response.status == (206 if spec else 200)
                actual = int(response.headers["Content-Length"])
                assert actual == end - start, (spec, response.status, actual, end - start)
                if spec:
                    assert response.headers["Content-Range"] == f"bytes {start}-{end - 1}/{size}"
                original.seek(start)
                count = 0
                while block := response.read(256 * 1024):
                    assert block == original.read(len(block)), (spec, count)
                    count += len(block)
                assert count == end - start, (spec, count, end - start)
                total += count
        delivered = api("GET", dashboard)["relay_bytes"]
        assert delivered - before == total, (delivered - before, total)
        with urlopen(Request(url, headers=headers), timeout=60) as response:
            assert len(response.read(65536)) == 65536
            started = api("GET", dashboard)["relay_bytes"] - delivered
            assert 65536 <= started < size, (started, size)
        time.sleep(0.5)
        cancelled = api("GET", dashboard)["relay_bytes"] - delivered
        assert started <= cancelled < size // 2, (started, cancelled, size)
        with urlopen(Request(receiver.base + "/api/v1/auth/me", headers=headers), timeout=60) as response:
            assert response.status == 200
        with urlopen(Request(url, headers=headers), timeout=60) as response:
            assert len(response.read(65536)) == 65536
            assert api("POST", "/api/v1/auth/logout", token=login["access_token"], raw=True)[0] == 204
            try:
                response.read()
            except IncompleteRead as failure:
                assert len(failure.partial) < size // 2
            else:
                raise AssertionError("The relay finished a cancelled sign-in's download")
        print(f"[ok] Relay matched {total} bytes across whole, explicit, suffix and far reads. "
              f"First block after {started}/{size} bytes, cancellation stopped at {cancelled}, sign-out cut the transfer")


def raw_players(ctx, _items):
    api = ctx["api"]
    session = "/api/v1/playback/session"
    with relay(api) as receiver:
        for watch in (True, False):
            label = "Watch" if watch else "Listen"
            if watch:
                browser, page, token = sign_in(ctx, "raw-Watch")
            else:
                member = api("POST", "/api/v1/admin/users", {
                    "username": "listener", "display_name": "Listener", "password": ADMIN_PASSWORD, "is_admin": False,
                })
                grants = f"/api/v1/admin/users/{member['id']}/permissions"
                allowed = {"permissions": [{
                    "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
                }]}
                api("PUT", grants, allowed)
                browser, page, token = sign_in(ctx, "raw-Listen", username="listener")
            delivered = []

            def observe(response):
                if response.request.method == "GET" and response.url.startswith(receiver.base + "/api/v1/stream/"):
                    assert not {"authorization", "x-prism-relay-token"}.intersection(response.request.headers)
                    delivered.append((response.status, bool(urlsplit(response.url).query)))

            page.on("response", observe)
            page.route(api.base + session, lambda route: route.abort("connectionrefused"))
            if watch:
                page.get_by_test_id(f"media-card-{players.FILM}").first.click(position={"x": 20, "y": 20})
            else:
                attach_listen_meter(page)
            with page.expect_response(receiver.base + session, timeout=60_000) as opened:
                if watch:
                    page.get_by_test_id("detail-play-btn").click()
                else:
                    players.open_album(page)
            data = opened.value.json()
            assert data["delivery"] == "worker_stream", data["delivery"]
            wait_until(lambda: page.wait_for_timeout(50) or delivered, 8, "media response")
            assert all(status in (200, 206) and not query for status, query in delivered), delivered
            player = page.get_by_test_id(VIDEO if watch else "prism-audio-element")
            page.wait_for_function("media => media.error || media.currentTime > 0.5",
                                   arg=player.element_handle(), timeout=60_000)
            assert delivered and all(status in (200, 206) and not query for status, query in delivered), delivered
            path = data["stream_url"]
            assert player.evaluate("media => media.currentSrc") == receiver.base + path
            assert receiver("GET", path + "?extra=1", raw=True)[0] == 403
            assert receiver("DELETE", path, raw=True)[0] == 403
            assert receiver("GET", path + "x", raw=True)[0] == 403
            assert receiver("GET", path.replace(data["session_id"], str(uuid.uuid4())), raw=True)[0] == 403
            assert api("GET", path, raw=True)[0] in (401, 403, 404)
            assert receiver("HEAD", path, raw=True)[0] == 200
            player.evaluate("media => { media.currentTime = 35; }")
            page.wait_for_function("media => !media.seeking && media.currentTime > 35.3",
                                   arg=player.element_handle(), timeout=60_000)
            if watch:
                assert player.evaluate("video => video.videoWidth > 0 && video.getVideoPlaybackQuality().totalVideoFrames > 0")
                kids = api("POST", "/api/v1/me/profiles", {
                    "name": "Away", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
                })
                api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"]}, token=token)
                api("POST", "/api/v1/me/profiles/select", {"profile_id": None, "password": ADMIN_PASSWORD}, token=token)
            else:
                heard = hear(player, 290)
                api("PUT", grants, {"permissions": []})
                assert receiver("HEAD", path, raw=True)[0] == 403
                api("PUT", grants, allowed)
                assert receiver("HEAD", path, raw=True)[0] == 200
                assert api("POST", "/api/v1/auth/logout", token=token, raw=True)[0] == 204
            assert receiver("GET", path, raw=True)[0] in (401, 403, 404)
            wait_until(lambda: receiver("HEAD", path, raw=True)[0] == 403, 5, "withdrawing file link")
            browser.close()
            result = "decoded video" if watch else f"decoded {heard} Hz"
            print(f"[ok] Linked {label} {result} after a seek to 35 s, no account token in URL, old link revoked")


def cold_start(ctx, _item_id, *, rotate=False):
    api = ctx["api"]
    with relay(api) as receiver:
        browser, page, token = sign_in(ctx, "cold-start")
        page.get_by_test_id(f"media-card-{FILM}").first.wait_for()
        handshakes = []
        direct = []
        sessions = []
        key_state = """count => new Promise((resolve, reject) => {
            const open = indexedDB.open('prism-relay');
            open.onerror = () => reject(open.error);
            open.onsuccess = () => {
                const database = open.result;
                const read = database.transaction('keys').objectStore('keys').getAll();
                read.onerror = () => reject(read.error);
                read.onsuccess = () => {
                    const records = read.result;
                    if (records.length !== count) return resolve(false);
                    if (!count) return resolve(true);
                    const [record] = records;
                    resolve(Object.keys(record).sort().join() === 'ciphertext,iv' && record.iv.byteLength === 12 &&
                        record.ciphertext instanceof ArrayBuffer && record.ciphertext.byteLength > 16 &&
                        [...record.iv].join());
                };
                database.close();
            };
        })"""

        def observe(response):
            if response.url == receiver.base + "/_relay/auth" and response.request.method == "POST":
                if response.status == 403:
                    print("[cold-start] unknown device:", "unknown or revoked" in response.text())
                handshakes.append(response.status)
            if response.url == receiver.base + "/api/v1/playback/session" and response.request.method == "POST":
                sessions.append(response)

        def disconnect(route):
            direct.append(route.request.method)
            route.abort("connectionrefused")

        page.on("response", observe)
        if rotate:
            before = page.wait_for_function(key_state, arg=1, timeout=30_000).json_value()
            other = browser.new_page()
            other.goto(api.base)
            other.get_by_test_id(f"media-card-{FILM}").first.wait_for()
            page.route(api.base + "/api/v1/watch/home*", lambda route: route.fulfill(status=401), times=1)
            with page.expect_response(api.base + "/api/v1/auth/refresh", timeout=30_000) as refresh:
                page.reload(wait_until="domcontentloaded")
            assert refresh.value.status == 200
            token = refresh.value.json()["access_token"]
            page.get_by_test_id(f"media-card-{FILM}").first.wait_for(timeout=30_000)
            assert not handshakes
            wait_until(lambda: page.evaluate(key_state, 1) not in (False, before), 5, "link saved after token rotation")
            print("[ok] Direct refresh updated the encrypted relay credential before restart")
            # A tab opened before the refresh has never needed the relay, and its own token is spent.
            other.route(api.base + "/api/v1/**", lambda route: route.abort("connectionrefused"))
            with other.expect_response(lambda r: r.url.startswith(receiver.base + "/api/v1/items/"), timeout=30_000) as opened:
                other.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
            assert opened.value.status == 200, opened.value.status
            other.close()
            print("[ok] A tab from before the refresh opened the new credential and reached the worker over the relay")
        page.route(api.base + "/api/v1/**", disconnect)
        page.reload(wait_until="domcontentloaded")
        wait_until(lambda: page.wait_for_timeout(60) or handshakes, 8, "linked relay after restart")
        assert direct and handshakes == [200], (direct, handshakes)
        page.wait_for_function(key_state, arg=1, timeout=30_000)
        assert page.evaluate("""() => Object.keys(JSON.parse(localStorage.getItem('prism_session_v1')).relay).sort()""") == [
            "keyId", "url",
        ]
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20}, timeout=30_000)
        with page.expect_response(receiver.base + "/api/v1/playback/session", timeout=60_000) as opened:
            page.get_by_test_id("detail-play-btn").click()
        assert opened.value.json()["delivery"] == "worker_stream"
        player = page.get_by_test_id(VIDEO)

        def playing():
            state = player.evaluate("video => [video.videoWidth, video.currentTime, video.error?.code]", timeout=1000)
            assert state[0] > 0 and state[1] > 0.3 and not state[2], state
            return state

        frame = wait_until(playing, 60, "video after restart")
        deliveries = [response.json()["delivery"] for response in sessions]
        assert deliveries in (["worker_stream"], ["worker_stream", "worker_hls"]), deliveries
        print(f"[ok] {ctx['browser'].browser_type.name} after reload: {deliveries}, {frame[0]}px at {frame[1]:.3f} s")
        close = page.get_by_test_id("close-player-btn")
        if deliveries[-1] == "worker_hls":
            with page.expect_response(lambda response: response.request.method == "DELETE" and
                                      response.url.endswith("/" + sessions[-1].json()["session_id"])) as stop:
                close.click()
            assert stop.value.status == 204
        else:
            close.click()
        page.get_by_test_id("profile-switcher-btn").click()
        with page.expect_response(receiver.base + "/api/v1/auth/logout") as logged_out:
            page.get_by_test_id("sign-out-btn").click()
        assert logged_out.value.status == 204
        page.get_by_test_id("auth-username").wait_for()
        page.wait_for_function(key_state, arg=0, timeout=30_000)
        assert api("GET", "/api/v1/auth/me", token=token, raw=True)[0] == 401
        page.reload(wait_until="networkidle")
        assert handshakes == [200]
        browser.close()
        print("[ok] Fresh app with worker API offline reopened Watch, played through one handshake and signed out")


def linked_captions(ctx, _item_id):
    api = ctx["api"]
    with relay(api) as receiver:
        member = api("POST", "/api/v1/admin/users", {
            "username": "reader", "display_name": "Reader", "password": ADMIN_PASSWORD, "is_admin": False,
        })
        grants = f"/api/v1/admin/users/{member['id']}/permissions"
        allowed = {"permissions": [{
            "library_id": ctx["library_id"], "access_level": "read", "can_delete": False, "can_download": False,
        }]}
        api("PUT", grants, allowed)
        browser, page, _ = sign_in(ctx, "linked-captions", username="reader")
        reads = []

        def observe(response):
            if response.request.method == "GET" and response.url.startswith(receiver.base + "/api/v1/subtitles/"):
                headers = response.request.headers
                reads.append((response.status, "token=" in response.url,
                              "x-prism-relay-token" in headers, "authorization" in headers))

        page.on("response", observe)
        page.route(api.base + "/api/v1/playback/session", lambda route: route.abort("connectionrefused"))
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        with page.expect_response(receiver.base + "/api/v1/playback/session", timeout=60_000) as opened:
            page.get_by_test_id("detail-play-btn").click()
        session = opened.value.json()
        assert session["delivery"] == "worker_stream" and len(session["subtitles"]) == 2
        video = page.get_by_test_id(VIDEO)
        page.wait_for_function("video => video.videoWidth && video.currentTime > 0.25",
                               arg=video.element_handle(), timeout=60_000)
        video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
        page.wait_for_function("video => !video.seeking && Math.abs(video.currentTime - 7.33) < 0.1",
                               arg=video.element_handle(), timeout=30_000)
        expect_captions(video, "en", "English: Red", 7, 8)
        assert reads == [(200, False, True, True)], reads
        private_track = session["subtitles"][0]["url"]
        assert receiver("GET", private_track, raw=True)[0] == 200
        api("PUT", grants, {"permissions": []})
        assert receiver("GET", private_track, raw=True)[0] == 403
        choose_captions(video, "fr")
        page.get_by_text("Select the track again to retry.", exact=False).wait_for(timeout=30_000)
        assert reads[-1] == (403, False, True, True), reads
        assert video.evaluate("video => !video.error && video.paused && Math.abs(video.currentTime - 7.33) < 0.01")
        choose_captions(video, None)
        expect_captions(video, None, None)
        api("PUT", grants, allowed)
        assert receiver("GET", private_track, raw=True)[0] == 200
        choose_captions(video, "fr")
        expect_captions(video, "fr", "Français: Red", 7, 8)
        assert reads == [(status, False, True, True) for status in (200, 403, 200)], reads
        sources = video.evaluate("video => [...video.querySelectorAll('track')].map(node => node.src)")
        assert len(set(sources)) == 2 and all(source.startswith("blob:") for source in sources)
        page.get_by_test_id("close-player-btn").click()
        page.wait_for_function("""async sources => (await Promise.all(sources.map(source =>
            fetch(source).then(() => false, () => true)))).every(Boolean)""", arg=sources, timeout=30_000)
        browser.close()
        print("[ok] Captions used headers, denied French after revocation, retried in place and released both tracks")


def mpv_movie(media, *, capped=False):
    clip = subtitled_movie(media) if capped else make_subtitled_movie(media)
    clip.with_suffix(".es.ass").write_text(r"""[Script Info]
ScriptType: v4.00+
PlayResX: 320
PlayResY: 180
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{\i1}Rojo{\i0}
""", encoding="utf-8")


def linked_mpv(ctx, _item_id, *, capped=False):
    api = ctx["api"]
    storage = f"http://{ctx['s3_host']}/{S3_BUCKET}/media/" if ctx["s3_host"] else None
    session = "/api/v1/playback/session"
    tracks = []
    loaded = []

    def invoke(command):
        if command["command"] == "mpv_load":
            loaded.append(command["subtitles"])
        reply = send(command)
        tracks.extend(event["tracks"] for event in reply["events"] if event["kind"] == "tracks")
        if command["command"] == "mpv_set_subtitle_track":
            tracks.append(reply["result"]["Ok"])
        return reply

    with relay(api) as receiver, native_engine(receiver.base, s3_prefix=storage) as send:
        if capped:
            api("POST", "/api/v1/me/profiles", {
                "name": "Limited", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
                "max_bitrate_bps": 2_000_000,
            })
        browser, page, token = sign_in(ctx, "mpv-relay", init_script=ADAPTER)
        page.expose_function("nativeCommand", invoke)
        if capped:
            page.get_by_test_id("profile-switcher-btn").click()
            page.get_by_test_id("profile-option-Limited").click()
            page.locator('[data-testid="profile-switcher-btn"][data-active-profile="Limited"]').wait_for(timeout=30_000)
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        page.route(api.base + session, lambda route: route.abort("connectionrefused"))
        with page.expect_response(receiver.base + session, timeout=60_000) as opened:
            page.get_by_test_id("detail-play-btn").click()
        data = opened.value.json()
        expected = "worker_hls" if capped else "s3_direct" if storage else "worker_stream"
        assert data["delivery"] == expected, data["delivery"]
        stage = page.get_by_test_id("mpv-stage")
        wait_until(lambda: int(stage.get_attribute("data-position-ms", timeout=1000)) > 250, 60, "linked mpv")
        assert len(loaded) == 1 and len(loaded[0]) == 3
        menu = page.get_by_test_id("mpv-subtitle-select")
        for language, label in [("es", "Spanish"), ("fr", "French")]:
            option = menu.locator("option").filter(has_text=label)
            menu.select_option(option.get_attribute("value", timeout=30_000))
            selected = next(sub["id"] for sub in data["subtitles"] if sub["language"] == language)
            wait_until(lambda: menu.locator("option:checked").inner_text(timeout=1000).startswith(label) and
                       any(track["sidecar_id"] == selected and track["selected"] for track in tracks[-1]),
                       5, f"libmpv to select the {label} file")
        assert {track["sidecar_id"] for track in tracks[-1] if track["track_type"] == "sub"} == {
            sub["id"] for sub in data["subtitles"]
        }
        for sub in loaded[0]:
            assert token not in sub["url"] and not urlsplit(sub["url"]).query
            path = urlsplit(sub["url"]).path
            assert path.startswith(f"/api/v1/subtitles/{data['session_id']}/native/")
            status, headers, body = receiver("GET", path, raw=True)
            assert status == 200
            if sub["lang"] == "es":
                assert body.startswith(b"[Script Info]") and rb"{\i1}Rojo{\i0}" in body
            else:
                assert body.startswith(b"WEBVTT") and b": Red" in body
            assert "no-store" in (headers.get("cache-control") or headers.get("Cache-Control"))
            assert api("GET", path, raw=True)[0] in (401, 403, 404)
            assert receiver("GET", path + "?extra=1", raw=True)[0] == 403
            assert receiver("DELETE", path, raw=True)[0] == 403
            assert receiver("GET", path.replace(sub["id"], data["media_file_id"]), raw=True)[0] == 404
            assert receiver("GET", path.replace(data["session_id"], str(uuid.uuid4())), raw=True)[0] == 403
            if not storage:
                stream = data.get("native_hls_url") or data["stream_url"]
                movie_key = stream.split("/native/")[1].split("/")[0]
                caption_key = path.split("/native/")[1].split("/")[0]
                assert receiver("GET", path.replace(caption_key, movie_key), raw=True)[0] == 403
                assert receiver("HEAD", stream.replace(movie_key, caption_key), raw=True)[0] == 403
        if capped:
            with page.expect_response(lambda response: response.request.method == "DELETE" and
                                      response.url.endswith("/" + data["session_id"])) as stop:
                page.get_by_test_id("close-player-btn").click()
            assert stop.value.status == 204
        elif storage:
            api("POST", "/api/v1/auth/logout", token=token)
        else:
            kids = api("POST", "/api/v1/me/profiles", {
                "name": "Away", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
            })
            api("POST", "/api/v1/me/profiles/select", {"profile_id": kids["id"]}, token=token)
            api("POST", "/api/v1/me/profiles/select", {"profile_id": None, "password": ADMIN_PASSWORD}, token=token)
        assert receiver("GET", path, raw=True)[0] in (401, 403, 404)
        wait_until(lambda: receiver("GET", path, raw=True)[0] == 403, 5, "withdrawn mpv subtitles")
        # A profile change or logout revokes the links while mpv is still playing.
        page.evaluate("() => window.stopMpvPolling()")
        browser.close()
        print(f"[ok] {expected} loaded SRT, WebVTT and ASS in libmpv, selected Spanish and French and withdrew access")


def reading_files(media):
    books = media / "Books"
    make_epub(books / "Sea Glass.epub", "Sea Glass", None, [
        ("First", "The tide fell."), ("Second", "We found the shells."),
    ])
    make_pdf(books / "Field Notes.pdf", "Field Notes", 3)
    comics = load_fixture_module("generate_comic_fixtures")
    with zipfile.ZipFile(books / "Vault Rangers 009.cbz", "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("ComicInfo.xml", comics.comic_info("Vault Rangers", "9", "Cipher Night", "Ada Vance", 2023, False, 5))
        for name, data in comics.pages(5):
            archive.writestr(name, data)


def books_ready(api):
    wait_until(lambda: len(api("GET", "/api/v1/read/home")["all_books"]) == 3, 120, "three books")


def raw_readers(ctx, _items):
    api = ctx["api"]
    with relay(api) as receiver:
        browser, page, _ = sign_in(ctx, "raw-books")
        reads = []
        images = []

        def observe(response):
            if response.url.startswith(receiver.base + "/api/v1/artifacts/") and response.request.method == "GET":
                images.append((response.status, bool(urlsplit(response.url).query),
                               "x-prism-relay-token" in response.request.headers))
            if response.request.method == "GET" and response.url.startswith(receiver.base + "/api/v1/stream/"):
                assert not urlsplit(response.url).query
                assert "no-store" in response.headers.get("cache-control", "")
                assert response.status in (200, 206)
                reads.append((urlsplit(response.url).path, response.status))

        page.on("response", observe)
        go(page, "read", "library")
        page.route(api.base + "/api/v1/playback/session", lambda route: route.abort("connectionrefused"))
        page.get_by_test_id("book-card-Sea Glass").click(timeout=30_000)
        page.get_by_test_id("epub-content-viewport").filter(has_text="The tide fell.").wait_for(timeout=30_000)
        page.get_by_test_id("epub-next-btn").click()
        page.get_by_test_id("epub-content-viewport").filter(has_text="We found the shells.").wait_for(timeout=30_000)
        page.get_by_test_id("close-epub-btn").click()
        page.get_by_test_id("book-card-Field Notes").click(timeout=30_000)
        page.get_by_text("Page 1 of 3").wait_for(timeout=30_000)
        page.get_by_test_id("pdf-next-btn").click()
        page.get_by_text("Page 2 of 3").wait_for(timeout=30_000)
        page.get_by_test_id("close-pdf-btn").click()
        comic = page.get_by_test_id("book-card-Vault Rangers #9: Cipher Night")
        comic.scroll_into_view_if_needed()
        page.wait_for_function("""card => {
            const cover = card.querySelector('img');
            return cover?.complete && cover.naturalWidth > 0 &&
                card.closest('[data-card-text]').style.getPropertyValue('--card-accent');
        }""", arg=comic.element_handle(), timeout=30_000)
        assert images == [(200, False, True)], images
        source = comic.locator("img").first.evaluate("img => img.src")
        assert source.startswith("blob:")
        assert page.evaluate("async source => (await (await fetch(source)).blob()).size", source) > 0
        print("[ok] Read decoded the cover and its accent with one linked artwork request and no query token")
        open_comic(page, "Vault Rangers #9: Cipher Night")
        page.get_by_test_id("comic-next-btn").click()
        wait_indicator(page, "Page 2 of 5")
        assert len({path for path, _ in reads}) == 3 and reads[-1][1] == 206
        page.get_by_test_id("close-comic-btn").click()
        go(page, "watch", "movies")
        page.wait_for_function("async source => fetch(source).then(() => false, () => true)", arg=source, timeout=30_000)
        browser.close()
        print(f"[ok] Relay opened EPUB, PDF and CBZ and advanced each to the second chapter or page in {len(reads)} file reads")


def recover_conversion(ctx, receiver, client, headers, body):
    session = "/api/v1/playback/session"
    request = {**headers, "X-Prism-Playback-Request": str(uuid.uuid4())}
    direct = ctx["browser"].new_context(base_url=ctx["base"])
    payload = {**body, "start_position_ms": 4000,
               "capabilities": {**body["capabilities"], "max_bitrate_bps": 320000}}
    opened = direct.request.post(session, headers=request, data=payload)
    assert opened.ok and opened.json()["delivery"] == "worker_hls"
    original = opened.json()
    assert original["stream_start_ms"] > 0
    assert direct.request.post(session, headers=request, data=payload).status == 409
    different_start = {**payload, "start_position_ms": 5000}
    assert client.request.post(session, headers=request, data=different_start).status == 409
    other_audio = {**payload, "audio_stream_index": 2}
    assert client.request.post(session, headers=request, data=other_audio).status == 409
    lower_cap = {**payload, "capabilities": {**payload["capabilities"], "max_bitrate_bps": 160000}}
    assert client.request.post(session, headers=request, data=lower_cap).status == 409
    assert receiver("GET", original["native_hls_url"], raw=True)[0] == 403
    assert direct.request.get(original["native_hls_url"]).ok
    separate = {**request, "Authorization": "Bearer " + ctx["api"].token}
    independent = client.request.post(session, headers=separate, data=payload)
    assert independent.ok and independent.json()["session_id"] != original["session_id"]
    assert client.request.delete("/api/v1/transcode/" + independent.json()["session_id"], headers=separate).ok
    restored = client.request.post(session, headers=request, data=payload)
    assert restored.ok, restored.status
    job = restored.json()
    for field in ("session_id", "decision_reason", "stream_start_ms"):
        assert job[field] == original[field], field
    assert client.request.post(session, headers=request, data=payload).status == 409
    assert direct.request.get(original["native_hls_url"]).status == 401
    assert decode(receiver.base + job["native_hls_url"], 440)
    assert client.request.delete("/api/v1/transcode/" + job["session_id"], headers=headers).ok
    assert client.request.post(session, headers=request, data=payload).status == 404
    direct.close()
    print(f"[ok] Recovered 440 Hz at {job['stream_start_ms']} ms. Different device isolated. Changed start, audio, bitrate, reuse and stopped job denied")


def exercise(ctx, item_id):
    api = ctx["api"]
    with relay(api) as receiver:
        client, login = linked_client(ctx, receiver)
        headers = {"Authorization": "Bearer " + login["access_token"]}
        body = {"item_id": item_id, "audio_stream_index": 1,
                "capabilities": {"containers": ["mp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"],
                                 "supports_s3_direct_decrypt": True}}
        session = "/api/v1/playback/session"
        recover_conversion(ctx, receiver, client, headers, body)
        direct = api("POST", session, body)
        assert receiver("GET", direct["native_hls_url"], raw=True)[0] == 403
        api("DELETE", "/api/v1/transcode/" + direct["session_id"])
        opened = client.request.post(session, headers=headers, data=body)
        assert opened.ok, opened.status
        job = opened.json()
        assert job["delivery"] == "worker_hls"
        path = job["native_hls_url"]
        assert receiver("GET", job["stream_url"], raw=True)[0] == 403
        assert receiver("DELETE", path, raw=True)[0] == 403
        assert receiver("GET", path + "?unused=1", raw=True)[0] == 403
        assert receiver("GET", urljoin(path, "unrelated.json"), raw=True)[0] == 403
        assert receiver("GET", urljoin(path, "extra/index.m3u8"), raw=True)[0] == 403
        assert receiver("GET", path.replace(job["session_id"], direct["session_id"]), raw=True)[0] == 403
        assert receiver("GET", path.replace(path.split("/")[-2], "wrong"), raw=True)[0] == 403
        assert receiver("GET", "/api/v1/auth/me", raw=True)[0] == 403
        dashboard = "/api/v1/admin/dashboard?range=24h"
        before = api("GET", dashboard)
        total = 0
        for name in ("index.m3u8", "init.mp4", "seg_00000.m4s"):
            status, response_headers, data = receiver("GET", urljoin(path, name), raw=True)
            assert status == 200 and data, (name, status)
            assert (response_headers.get("cache-control") or response_headers.get("Cache-Control")) == "no-store"
            total += len(data)
        after = api("GET", dashboard)
        for field in ("traffic_bytes", "relay_bytes"):
            assert after[field] - before[field] == total, (field, after[field] - before[field], total)
        print(f"[ok] Headerless playlist, init and segment measured {total} bytes at the receiver and dashboard")
        # The tunnel answers one request at a time, so even hls.js must not be told that it can wait in it.
        playlist = client.request.get(path, headers={"Accept": "application/vnd.apple.mpegurl;reload=wait, */*"})
        assert playlist.ok and "#EXTINF:" in playlist.text() and "CAN-BLOCK-RELOAD" not in playlist.text()
        refreshed = client.request.post("/api/v1/auth/refresh", data={"refresh_token": login["refresh_token"]})
        assert refreshed.ok, refreshed.status
        headers["Authorization"] = "Bearer " + refreshed.json()["access_token"]
        url = receiver.base + path
        tone = decode(url, 440)
        if on_macos("a relayed conversion in WebKit", APPLE_HLS):
            native_relay(ctx, url)
        print(f"[ok] After refresh FFmpeg decoded {tone} Hz")
        settings = "/api/v1/admin/settings/relay"
        config = api("GET", settings)
        assert not config.get("worker_secret")
        api("PUT", settings, {**config, "enabled": False})
        wait_until(lambda: not receiver("GET", "/_relay/health")["worker_connected"], 8, "disconnect")
        assert receiver("GET", path, raw=True)[0] == 503
        api("PUT", settings, config)
        restored = connect(ctx, receiver, login["relay_linkage"])
        assert client.request.get("/api/v1/auth/me", headers=headers).status == 403
        client.close()
        client = restored
        assert decode(url, 440)
        print("[ok] Tunnel replacement restored the live conversion and retired the old relay token")
        stopped = client.request.delete("/api/v1/transcode/" + job["session_id"], headers=headers)
        assert stopped.status == 204
        assert receiver("GET", path, raw=True)[0] in (403, 404)
        wait_until(lambda: receiver("GET", path, raw=True)[0] == 403, 5, "relay withdrew stopped job")
        kids = api("POST", "/api/v1/me/profiles", {
            "name": "Kids", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
        })
        for action in ("switch", "logout"):
            opened = client.request.post(session, headers=headers, data=body)
            assert opened.ok, opened.status
            path = opened.json()["native_hls_url"]
            segment = urljoin(path, "seg_00000.m4s")
            assert receiver("GET", segment, raw=True)[0] == 200
            if action == "switch":
                result = client.request.post("/api/v1/me/profiles/select", headers=headers,
                                             data={"profile_id": kids["id"]})
            else:
                result = client.request.post("/api/v1/auth/logout", headers=headers)
            assert result.ok, result.status
            assert receiver("GET", segment, raw=True)[0] in (401, 403, 404)
            wait_until(lambda: receiver("GET", path, raw=True)[0] == 403, 5, f"relay withdrew job after {action}")
        assert client.request.get("/api/v1/auth/me", headers=headers).status == 403
        print("[ok] Stop, profile switch and logout revoked playlist and segment access")
        client.close()


def native_relay(ctx, url):
    page = ctx["browser"].new_page()
    page.set_content("<video muted playsinline></video>")
    page.evaluate("""url => {
        const video = document.querySelector('video');
        video.src = url;
        video.play().catch(() => {});
    }""", url)
    page.wait_for_function("""() => {
        const video = document.querySelector('video');
        return video.error || (video.videoWidth && video.currentTime > 0.3);
    }""", timeout=60_000)
    width, elapsed, error = page.locator("video").evaluate(
        "video => [video.videoWidth, video.currentTime, video.error?.code]")
    assert not error and width == 320 and elapsed > 0.3, (width, elapsed, error)
    page.close()
    print(f"[ok] Native WebKit played {width}px at {elapsed:.3f}s over the relay")


def fallback(ctx, item_id, *, lose_reply=False):
    api = ctx["api"]
    api("PUT", "/api/v1/admin/settings/transcode", {"max_concurrent_transcodes": 1, "hls_segment_duration_secs": 2})
    with relay(api) as receiver:
        api("POST", "/api/v1/me/profiles", {
            "name": "Away", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
            "max_bitrate_bps": 320000,
        })
        browser, page, _ = sign_in(ctx, "relay-player")
        page.get_by_test_id("profile-switcher-btn").click()
        page.get_by_test_id("profile-option-Away").click()
        page.locator('[data-testid="profile-switcher-btn"][data-active-profile="Away"]').wait_for(timeout=30_000)
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        play = page.get_by_test_id("detail-play-btn")
        play.wait_for()
        native = ctx["browser"].browser_type.name == "webkit"
        if native:
            page.evaluate("""for (const name of ['MediaSource', 'ManagedMediaSource', 'WebKitMediaSource']) {
                Object.defineProperty(window, name, { value: undefined });
            }""")
        attempts = []
        direct = []
        jobs = []
        stopped = []
        assets = []
        handshakes = []

        def record(response):
            if response.url == receiver.base + "/_relay/auth" and response.request.method == "POST":
                handshakes.append(response.status)
            if response.request.method == "GET" and response.url.startswith(receiver.base + "/api/v1/transcode/"):
                assert "/native/" in response.url
                assert not {"authorization", "x-prism-relay-token"}.intersection(response.request.headers)
                assets.append(response.status)
            if response.request.method == "POST" and response.url == receiver.base + "/api/v1/playback/session":
                jobs.append(response)
            if response.request.method == "DELETE" and response.url.startswith(receiver.base + "/api/v1/transcode/"):
                assert response.status in (204, 403)
                if response.status == 204:
                    stopped.append(response.url.rsplit("/", 1)[1])

        page.on("response", record)

        def disconnect(route):
            if route.request.url.endswith("/playback/session"):
                attempts.append(route.request.method)
            if lose_reply:
                response = route.fetch()
                assert response.ok and response.json()["delivery"] == "worker_hls"
                direct.append(response.json())
            route.abort("connectionrefused")

        page.route(api.base + "/api/v1/playback/session", disconnect)
        with page.expect_response(
            lambda response: response.url == receiver.base + "/api/v1/playback/session"
            and response.request.method == "POST", timeout=60_000,
        ) as opened:
            play.click()
        assert opened.value.status == 200 and attempts == ["POST"], (opened.value.status, attempts)
        if lose_reply:
            assert len(direct) == 1
            recovered = opened.value.json()
            assert recovered["session_id"] == direct[0]["session_id"], "Lost reply started a second conversion"
            assert recovered["stream_start_ms"] == direct[0]["stream_start_ms"]
            assert recovered["native_hls_url"] != direct[0]["native_hls_url"]
            assert receiver("GET", direct[0]["native_hls_url"], raw=True)[0] == 403
            assert api("GET", direct[0]["native_hls_url"], raw=True)[0] == 401
            assert receiver("GET", recovered["subtitles"][0]["url"], raw=True)[0] == 200
            print("[ok] Recovered one conversion after losing its direct reply and replaced its private URL")
        video = page.get_by_test_id(VIDEO)
        page.wait_for_function("""video => video.error || (video.currentTime > 0.5 && video.videoWidth)""",
                               arg=video.element_handle(), timeout=60_000)
        state = video.evaluate("video => [video.error?.code, video.currentTime, video.videoWidth]")
        assert not state[0] and state[2] > 0, state
        assert 1 <= len(jobs) <= 2, len(jobs)
        for response in jobs:
            assert response.json()["delivery"] == "worker_hls" and response.request.post_data_json["item_id"] == item_id
        job = jobs[-1].json()
        assert video.evaluate("(video, url) => video.src === url", receiver.base + job["native_hls_url"]) == native
        assert handshakes == [200], handshakes
        if lose_reply:
            # WebKit stops a seek at the end of what has been converted.
            page.wait_for_function("video => video.seekable.length && video.seekable.end(0) > 8",
                                   arg=video.element_handle(), timeout=60_000)
            video.evaluate("video => { video.pause(); video.currentTime = 7.33; }")
            choose_captions(video, "fr")
            expect_captions(video, "fr", "Français: Red", 7, 8)
        if not native:
            assert len(assets) >= 3 and all(status == 200 for status in assets), assets
        settings = "/api/v1/admin/settings/relay"
        config = api("GET", settings)
        api("PUT", settings, {**config, "enabled": False})
        wait_until(lambda: not receiver("GET", "/_relay/health")["worker_connected"], 8, "disconnect")
        api("PUT", settings, config)
        wait_until(lambda: receiver("GET", "/_relay/health")["linked_devices"] >= 2, 8, "reconnect")
        reveal_video_controls(page)
        with page.expect_response(lambda response: response.request.method == "DELETE" and response.status == 204
                                  and response.url == receiver.base + "/api/v1/transcode/" + job["session_id"],
                                  timeout=30_000) as stop:
            page.get_by_test_id("close-player-btn").click()
        assert stop.value.status == 204
        assert handshakes == [200, 200], handshakes
        assert stopped == [response.json()["session_id"] for response in jobs]
        browser.close()
        print(f"[ok] {ctx['browser'].browser_type.name}: recovered from direct failure, played {state[2]}px and stopped {len(jobs)} job(s) over relay")


def encrypted_library(api, connection=None):
    if connection is None:
        connection, = api("GET", "/api/v1/admin/storage-connections")
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Encrypted S3", "driver_kind": "s3", "storage_connection_id": connection["id"],
        "encrypt_s3": True, "s3_filename_mode": "object_id", "root_path_or_prefix": "imports",
        "access_mode": "read_write", "watch_enabled": False,
    })
    return api("POST", "/api/v1/admin/libraries", {
        "name": "Encrypted imports", "content_type": "mixed", "default_upload_source_id": source["id"],
        "sources": [{"source_id": source["id"], "priority": 0, "include_globs": [], "exclude_globs": [],
                     "allow_uploads": True}],
    })["id"]


def encrypted(ctx, _movie):
    api = ctx["api"]
    library_id = encrypted_library(api)
    title = "Wide Water"
    track = ctx["worker_log"].parent / f"01 - {title}.mp3"
    audio(track, 320, 480, codec=("-c:a", "libmp3lame", "-b:a", "256k"),
          tags={"title": title, "artist": "Blue Shoal", "album": "Inlets", "track": "1"})
    original = track.read_bytes()
    with relay(api) as receiver:
        browser, page, _ = sign_in(ctx, "relay-s3")
        import_files(page, [track])
        item = wait_until(lambda: listen_item(api, "track", title), 120, "encrypted track")
        detail = api("GET", f"/api/v1/items/{item['id']}")
        assert detail["files"][0]["is_encrypted_s3"]
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        play = page.get_by_test_id(f"track-row-{title}").get_by_role("button", name=f"Play {title}")
        play.wait_for()
        attach_listen_meter(page)
        controls, reads, streams, links = [], [], [], []
        session = "/api/v1/playback/session"

        def record(response):
            address = urlsplit(response.url)
            if address.netloc == ctx["s3_host"] and response.request.method == "GET":
                assert not {"authorization", "x-prism-relay-token"}.intersection(response.request.headers)
                reads.append((response.status, response.headers.get("content-range"), int(response.headers["content-length"])))
                links.append(response.url)
            elif address.path.startswith(("/api/v1/stream/", "/api/v1/transcode/", "/api/v1/download/")):
                streams.append(response.status)
            elif response.request.method == "POST" and address.path.startswith(session):
                assert response.url.startswith(receiver.base + session)
                controls.append(response)

        page.on("response", record)
        page.route(api.base + session, lambda route: route.abort("connectionrefused"))
        dashboard = "/api/v1/admin/dashboard?range=24h"
        before = api("GET", dashboard)
        previous = library_bytes(api, library_id)
        started = time.monotonic()
        with page.expect_response(receiver.base + session) as opened:
            play.click()
        result = opened.value.json()
        assert result["delivery"] == "s3_direct" and result["decryption"]
        assert opened.value.request.post_data_json["item_id"] == item["id"]
        player = page.get_by_test_id("prism-audio-element")
        first_tone = hear(player, 480)
        source = player.evaluate("media => { media.pause(); return media.src; }")
        assert urlsplit(source).path.startswith("/prism-media/") and not urlsplit(source).query
        first = sum(length for _, _, length in reads)
        assert 0 < first < len(original) // 2 and result["stream_url"] == links[0], first
        sample = page.evaluate("""async url => {
            const response = await fetch(url, {headers: {Range: 'bytes=65518-65681'}});
            return [response.status, Array.from(new Uint8Array(await response.arrayBuffer()))];
        }""", source)
        assert sample[0] == 206 and bytes(sample[1]) == original[65518:65682]
        print(f"[ok] Listen decoded {first_tone} Hz after {first} of {len(original)} bytes and matched a cross-chunk sample")
        page.wait_for_timeout(max(0, (32 - (time.monotonic() - started)) * 1000))
        previous_reads = len(reads)
        renewed = receiver.base + session + "/" + result["session_id"] + "/renew"
        with page.expect_response(renewed) as renewal:
            player.evaluate("media => { media.currentTime = 280.5; }")
        page.wait_for_function("""media => !media.seeking && media.paused && media.readyState >= 2
                               && Math.abs(media.currentTime - 280.5) < 0.1""", arg=player.element_handle())
        assert renewal.value.ok and renewal.value.json()["stream_url"] == links[-1] != links[0]
        assert any(int(span.split()[1].split("-")[0]) > 0.75 * len(original) for _, span, _ in reads[previous_reads:])
        player.evaluate("media => media.play()")
        page.wait_for_function("media => media.currentTime > 280.8", arg=player.element_handle())
        second_tone = hear(player, 480)
        page.get_by_role("button", name="Stop", exact=True).click()
        assert page.evaluate("async url => (await fetch(url)).status", source) == 410
        assert stored_file_keys(page) == 0 and track.read_bytes() == original
        assert controls == [opened.value, renewal.value]
        control_bytes = sum(len(response.body()) + len(response.request.post_data_buffer or b"") for response in controls)
        size = sum(length for _, _, length in reads)
        assert size < len(original) and all(status == 206 and span and length <= 1024 * 1024
                                           for status, span, length in reads), reads
        after = api("GET", dashboard)
        assert not streams and library_bytes(api, library_id) == previous, streams
        for field in ("traffic_bytes", "relay_bytes"):
            assert after[field] == before[field], (field, after[field] - before[field])
        print(f"[ok] One renewal at 280.5 s, {second_tone} Hz, {size} bytes in {len(reads)} MinIO ranges, "
              f"{control_bytes} control body bytes and zero worker or relay media bytes. Stop returned 410")
        film_title, clip = range_movie(track.parent)
        import_files(page, [clip])
        wait_until(lambda: movie_by_title(api, film_title), 120, "encrypted film")
        browser.close()
        revoke_playback(ctx, receiver, library_id, title, watch=False)
        revoke_playback(ctx, receiver, library_id, film_title, watch=True)


def revoke_playback(ctx, receiver, library_id, title, *, watch):
    api = ctx["api"]
    username = "viewer" if watch else "listener"
    member = api("POST", "/api/v1/admin/users", {
        "username": username, "display_name": username.title(), "password": ADMIN_PASSWORD, "is_admin": False,
    })
    grants = f"/api/v1/admin/users/{member['id']}/permissions"
    allowed = {"permissions": [{
        "library_id": library_id, "access_level": "read", "can_delete": False, "can_download": False,
    }]}
    api("PUT", grants, allowed)
    browser, page, _ = sign_in(ctx, f"relay-{username}", username=username)
    if watch:
        page.get_by_test_id(f"media-card-{title}").first.click(position={"x": 20, "y": 20})
        play = page.get_by_test_id("detail-play-btn")
        retry = page.get_by_role("button", name="Retry playback")
        alert = page.get_by_test_id("video-player-modal").get_by_role("alert")
    else:
        go(page, "listen", "music")
        page.get_by_test_id("browse-tile-songs").click()
        attach_listen_meter(page)
        play = page.get_by_test_id(f"track-row-{title}").get_by_role("button", name=f"Play {title}")
        retry = page.get_by_test_id("mini-player-toggle")
        alert = page.get_by_test_id("mini-player-subtitle")
    player = page.get_by_test_id(VIDEO if watch else "prism-audio-element")
    renewals, handshakes, reads = [], [], []

    def observe(response):
        if response.url == receiver.base + "/_relay/auth":
            handshakes.append(response.status)
        if response.url.endswith("/renew"):
            assert response.url.startswith(receiver.base + "/")
            renewals.append(response.status)
        if urlsplit(response.url).netloc == ctx["s3_host"]:
            reads.append(response.status)

    page.on("response", observe)
    session = "/api/v1/playback/session"
    page.route(api.base + session, lambda route: route.abort("connectionrefused"))
    with page.expect_response(receiver.base + session) as opened:
        play.click()
    assert opened.value.json()["decryption"]
    if watch:
        page.wait_for_function("media => media.videoWidth === 640 && media.currentTime > 0.5", arg=player.element_handle())
    else:
        hear(player, 480)
    source = player.evaluate("media => { media.pause(); return media.src; }")
    api("PUT", grants, {"permissions": []})
    page.wait_for_timeout(31_000)
    previous = len(reads)
    denied = page.evaluate("""async url => {
        try {
            const result = await fetch(url, {headers: {Range: 'bytes=6800000-6800100'}});
            return (await result.arrayBuffer()).byteLength === 0;
        } catch { return true; }
    }""", source)
    assert denied and len(reads) == previous, (denied, previous, len(reads))
    alert.filter(has_text="renew").wait_for(timeout=30_000)
    retired = page.evaluate("async url => (await fetch(url, {method:'HEAD'})).status", source)
    assert (renewals, handshakes, retired) == ([403], [200], 410), (renewals, handshakes, retired)
    if watch:
        assert player.count() == 0
    else:
        assert player.evaluate("media => media.paused && !media.hasAttribute('src')")
    api("PUT", grants, allowed)
    with page.expect_response(receiver.base + session) as reopened:
        retry.click()
    assert reopened.value.json()["session_id"] != opened.value.json()["session_id"]
    if watch:
        page.wait_for_function("media => media.videoWidth === 640 && media.readyState >= 2", arg=player.element_handle())
    else:
        hear(player, 480)
    assert player.evaluate("media => media.src") != source
    assert handshakes == [200]
    assert page.evaluate("async url => (await fetch(url)).status", source) == 410
    if watch:
        page.get_by_test_id("close-player-btn").click()
    else:
        page.get_by_role("button", name="Stop", exact=True).click()
    browser.close()
    print(f"[ok] {username}: one denial, no new handshake or storage read, restored access played from a fresh link")


def lost_replies(ctx, _movie):
    api = ctx["api"]
    with relay(api) as receiver:
        results = []
        for action in ("playlist", "refresh"):
            browser, page, _ = sign_in(ctx, f"relay-{action}")
            wait_until(lambda: receiver("GET", "/_relay/health")["linked_devices"] >= (2 if action == "playlist" else 3), 8, "relay linkage")
            path = "/api/v1/playlists" if action == "playlist" else "/api/v1/auth/refresh"
            committed, repeated = [], []

            def lose(route):
                if route.request.method != "POST":
                    if committed:
                        return route.abort("connectionrefused")
                    return route.continue_()
                response = route.fetch()
                assert response.ok, response.status
                committed.append(response.json())
                route.abort("connectionreset")

            def observe(request):
                if request.method == "POST" and request.url == receiver.base + path:
                    repeated.append(request.method)

            page.on("request", observe)
            page.route(api.base + path, lose)
            if action == "playlist":
                go(page, "listen", "playlists")
                page.get_by_test_id("new-playlist-btn").click()
                page.get_by_test_id("new-playlist-name").fill("Distant Shore")
                page.get_by_test_id("create-playlist-btn").click()
                page.locator('[data-testid="create-playlist-error"], [data-testid="playlist-detail"]').first.wait_for()
                matches = [row for row in api("GET", path) if row["name"] == "Distant Shore"]
                results.append((action, len(committed), len(repeated), len(matches)))
                assert "Check your playlists" in page.get_by_test_id("create-playlist-error").inner_text()
                page.get_by_role("button", name="Cancel", exact=True).click()
                page.get_by_test_id("playlist-card-Distant Shore").click()
                page.get_by_test_id("playlist-detail").wait_for()
                page.get_by_test_id("playlist-back-btn").click()
                page.get_by_test_id("new-playlist-btn").click()
                page.get_by_test_id("new-playlist-name").fill("Shallow Bay")
                with page.expect_response(lambda response: response.url == receiver.base + path
                                          and response.request.method == "POST") as created:
                    page.get_by_test_id("create-playlist-btn").click()
                assert created.value.ok and created.value.json()["playlist"]["name"] == "Shallow Bay"
                assert len(committed) == 1 and repeated == ["POST"]
            else:
                page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
                page.route(api.base + "/api/v1/playback/session", lambda route: route.fulfill(status=401), times=1)
                page.get_by_test_id("detail-play-btn").click()
                page.locator('[data-testid="video-player-modal"] [role="alert"], [data-testid="auth-username"]').first.wait_for()
                assert len(committed) == 1
                status = api("GET", "/api/v1/auth/me", token=committed[0]["access_token"], raw=True)[0]
                results.append((action, len(committed), len(repeated), status))
            browser.close()
        assert results == [("playlist", 1, 0, 1), ("refresh", 1, 0, 200)], results
        print("[ok] Lost direct replies left one playlist and a valid rotated session without replay over the relay")


def fixture(media):
    return movie(media, duration=12, gop=48, size="320x180")


if __name__ == "__main__":
    relay_settings(enabled=True)
    relay_settings(enabled=False)
    run_media_test(large_movie, prepare, raw_ranges)
    run_media_test(players.library, players.prepare, raw_players)
    run_media_test(fixture, prepare, cold_start)
    run_media_test(fixture, prepare, cold_start, webkit=True)
    run_media_test(make_subtitled_movie, prepare, lambda ctx, item: cold_start(ctx, item, rotate=True))
    run_media_test(make_subtitled_movie, prepare, linked_captions)
    if on_macos("mpv over the relay", BRIDGE):
        run_media_test(mpv_movie, prepare, linked_mpv)
        run_media_test(lambda media: mpv_movie(media, capped=True), prepare,
                       lambda ctx, item: linked_mpv(ctx, item, capped=True))
        run_remote(linked_mpv, fixture=mpv_movie, link_ttl=None)
    run_media_test(reading_files, books_ready, raw_readers)
    run_media_test(fixture, prepare, exercise, webkit=True)
    native = on_macos("relay recovery in WebKit instead of Chromium", APPLE_HLS)
    if native:
        run_media_test(fixture, prepare, fallback, webkit=True)
    run_media_test(lambda media: add_subtitles(fixture(media)), prepare,
                   lambda ctx, item: fallback(ctx, item, lose_reply=True), webkit=native)
    run_media_test(fixture, prepare, fallback)
    run_remote(encrypted, fixture=fixture, link_ttl=30)
    run_media_test(fixture, prepare, lost_replies)
