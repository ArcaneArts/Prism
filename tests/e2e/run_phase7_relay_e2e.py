"""Decode private HLS through a live linked relay without player request headers."""

import hashlib
import hmac
import os
import secrets
import signal
import subprocess
import sys
from contextlib import contextmanager
from urllib.parse import urljoin

sys.dont_write_bytecode = True

from run_phase6_web_e2e import ADMIN_PASSWORD, ROOT, Api, pick_free_port, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import FILM, VIDEO, prepare, run_media_test, sign_in
from run_phase7_native_hls_e2e import decode


@contextmanager
def relay(api):
    address = f"127.0.0.1:{pick_free_port()}"
    secret = secrets.token_hex(32)
    receiver = Api(f"http://{address}")
    process = subprocess.Popen([ROOT / "target/debug/prism-relay", "--bind", address],
                               env={**os.environ, "PRISM_RELAY_WORKER_SECRET": secret},
                               stdout=subprocess.DEVNULL)
    try:
        api("PUT", "/api/v1/admin/settings/relay", {
            "enabled": True, "relay_url": receiver.base, "worker_secret": secret, "connected": False,
        })
        yield receiver
    finally:
        process.send_signal(signal.SIGINT)
        try:
            process.wait(timeout=8)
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
    wait_until(lambda: receiver("GET", "/_relay/health")["linked_devices"] >= 2, 12, "linkage sync")
    nonce = receiver("GET", "/_relay/challenge")["nonce_hex"]
    key = hashlib.sha256(linkage["linkage_key"].encode()).digest()
    proof = hmac.digest(key, bytes.fromhex(nonce), "sha256").hex()
    result = receiver("POST", "/_relay/auth", {
        "key_id": linkage["key_id"], "nonce_hex": nonce, "proof_hex": proof,
    })
    return ctx["browser"].new_context(base_url=receiver.base, extra_http_headers={
        "X-Prism-Relay-Token": result["relay_session_token"],
    })


def exercise(ctx, item_id):
    api = ctx["api"]
    with relay(api) as receiver:
        client, login = linked_client(ctx, receiver)
        headers = {"Authorization": "Bearer " + login["access_token"]}
        body = {"item_id": item_id, "audio_stream_index": 1,
                "capabilities": {"containers": ["mp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"],
                                 "supports_s3_direct_decrypt": True}}
        session = "/api/v1/playback/session"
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
        refreshed = client.request.post("/api/v1/auth/refresh", data={"refresh_token": login["refresh_token"]})
        assert refreshed.ok, refreshed.status
        headers["Authorization"] = "Bearer " + refreshed.json()["access_token"]
        url = receiver.base + path
        tone = decode(url, 440)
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
        }""", timeout=15000)
        width, elapsed, error = page.locator("video").evaluate(
            "video => [video.videoWidth, video.currentTime, video.error?.code]")
        assert not error and width == 320 and elapsed > 0.3, (width, elapsed, error)
        page.close()
        print(f"[ok] After refresh FFmpeg decoded {tone} Hz and native WebKit played {width}px at {elapsed:.3f}s")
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


def fallback(ctx, item_id):
    api = ctx["api"]
    with relay(api) as receiver:
        api("POST", "/api/v1/me/profiles", {
            "name": "Away", "is_kids": True, "max_content_rating": "PG", "allow_unrated": True,
            "max_bitrate_bps": 320000,
        })
        browser, page, _ = sign_in(ctx, "relay-player")
        page.get_by_test_id("profile-switcher-btn").click()
        page.get_by_test_id("profile-option-Away").click()
        page.locator('[data-testid="profile-switcher-btn"][data-active-profile="Away"]').wait_for(timeout=8000)
        page.get_by_test_id(f"media-card-{FILM}").first.click(position={"x": 20, "y": 20})
        play = page.get_by_test_id("detail-play-btn")
        play.wait_for()
        native = ctx["browser"].browser_type.name == "webkit"
        if native:
            page.evaluate("""for (const name of ['MediaSource', 'ManagedMediaSource', 'WebKitMediaSource']) {
                Object.defineProperty(window, name, { value: undefined });
            }""")
        attempts = []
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
            route.abort("connectionrefused")

        page.route(api.base + "/api/v1/playback/session", disconnect)
        with page.expect_response(
            lambda response: response.url == receiver.base + "/api/v1/playback/session"
            and response.request.method == "POST", timeout=10000,
        ) as opened:
            play.click()
        assert opened.value.status == 200 and attempts == ["POST"], (opened.value.status, attempts)
        video = page.get_by_test_id(VIDEO)
        page.wait_for_function("""video => video.error || (video.currentTime > 0.5 && video.videoWidth)""",
                               arg=video.element_handle(), timeout=15000)
        state = video.evaluate("video => [video.error?.code, video.currentTime, video.videoWidth]")
        assert not state[0] and state[2] > 0, state
        assert 1 <= len(jobs) <= 2, len(jobs)
        for response in jobs:
            assert response.json()["delivery"] == "worker_hls" and response.request.post_data_json["item_id"] == item_id
        job = jobs[-1].json()
        assert video.evaluate("(video, url) => video.src === url", receiver.base + job["native_hls_url"]) == native
        assert handshakes == [200], handshakes
        if not native:
            assert len(assets) >= 3 and all(status == 200 for status in assets), assets
        settings = "/api/v1/admin/settings/relay"
        config = api("GET", settings)
        api("PUT", settings, {**config, "enabled": False})
        wait_until(lambda: not receiver("GET", "/_relay/health")["worker_connected"], 8, "disconnect")
        api("PUT", settings, config)
        wait_until(lambda: receiver("GET", "/_relay/health")["linked_devices"] >= 2, 8, "reconnect")
        with page.expect_response(lambda response: response.request.method == "DELETE" and response.status == 204
                                  and response.url == receiver.base + "/api/v1/transcode/" + job["session_id"],
                                  timeout=8000) as stop:
            page.get_by_test_id("close-player-btn").click()
        assert stop.value.status == 204
        assert handshakes == [200, 200], handshakes
        assert stopped == [response.json()["session_id"] for response in jobs]
        browser.close()
        print(f"[ok] {ctx['browser'].browser_type.name}: recovered from direct failure, played {state[2]}px and stopped {len(jobs)} job(s) over relay")


def fixture(media):
    movie(media, duration=12, gop=48, size="320x180")


if __name__ == "__main__":
    run_media_test(fixture, prepare, exercise, webkit=True)
    run_media_test(fixture, prepare, fallback, webkit=True)
    run_media_test(fixture, prepare, fallback)
