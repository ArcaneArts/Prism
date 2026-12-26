"""Exercise TMDB changes and provider failures with disposable credentials and a local origin."""

import json
import os
import secrets
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

sys.dont_write_bytecode = True

from playwright.sync_api import expect, sync_playwright

from run_phase7_audio_e2e import add_library
from run_phase7_web_e2e import ADMIN_PASSWORD, Api, capture, go, sign_in, start_worker, stop_worker


SETTINGS = "/api/v1/admin/settings/providers"
SEARCH = "/api/v1/identify/search?kind=movie&q="


@contextmanager
def provider(key, token):
    held, release = threading.Event(), threading.Event()
    calls = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass  # Never record query keys.

        def do_GET(self):
            args = parse_qs(urlsplit(self.path).query)
            query = args.get("query", [""])[0]
            bearer = self.headers.get("Authorization")
            if args.get("api_key") == [key] and not bearer:
                source = "key"
            elif bearer == "Bearer " + token and "api_key" not in args:
                source = "token"
            else:
                source = "unknown"
            calls.append((query, source))
            if query == "Dropped":
                self.close_connection = True
                return
            if query == "Held":
                held.set()
                release.wait(15)
            status = {"Rejected": 401, "Limited": 429, "Unavailable": 503}.get(query, 200)
            data = json.dumps({"results": [{"id": 88, "title": query, "release_date": "2024-06-07"}]}).encode()
            if query == "Malformed" or status != 200:
                data = b"unexpected provider content"
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", calls, held, release
        finally:
            release.set()
            server.shutdown()
            thread.join()


def login(api, username):
    return api("POST", "/api/v1/auth/login", {
        "username": username, "password": ADMIN_PASSWORD, "device_id": username,
        "device_name": "Test browser", "platform": "web",
    })["access_token"]


def check_reply(api, configured):
    settings = api("GET", SETTINGS)
    assert settings["tmdb_api_key"] is None and settings["tmdb_configured"] is configured
    assert api("GET", "/api/v1/info")["tmdb_configured"] is configured


def change_settings(ctx, key, token, calls, held, release):
    api = ctx["api"]
    check_reply(api, False)
    api("POST", "/api/v1/admin/users", {
        "username": "reader", "display_name": "Reader", "password": ADMIN_PASSWORD, "is_admin": False,
    })
    member = login(api, "reader")
    assert api("GET", SETTINGS, token=member, raw=True)[0] == 403
    assert api("PUT", SETTINGS, {"tmdb_configured": True, "tmdb_api_key": "denied"}, token=member, raw=True)[0] == 403
    browser, page, _ = sign_in(ctx, "provider")
    go(page, "admin", "settings")
    edit = page.get_by_test_id("admin-edit-tmdb")
    field = page.get_by_test_id("admin-tmdb-input")
    save = page.get_by_test_id("admin-tmdb-save")

    def store(value):
        edit.click()
        expect(field).to_have_value("")
        field.fill("  " + value + "  ")
        with page.expect_response(lambda r: r.url.endswith(SETTINGS) and r.request.method == "PUT") as update:
            save.click()
        assert update.value.ok and update.value.json()["tmdb_api_key"] is None
        expect(edit).to_have_text("Change key")
        check_reply(api, True)

    store(key)
    failures = [("Rejected", b"401"), ("Limited", b"429"), ("Unavailable", b"503"),
                ("Malformed", b"invalid"), ("Dropped", b"failed")]
    for query, error in failures:
        status, _, body = api("GET", SEARCH + query, token=member, raw=True)
        assert status == 502 and calls[-1] == (query, "key"), (query, status)
        assert key.encode() not in body, "TMDB failure disclosed the configured key to a member"
        assert b"127.0.0.1" not in body and b"unexpected provider content" not in body
        assert error in body and json.loads(body)["code"] == "provider_error", query
    print("[ok] Member cannot manage credentials. TMDB failures preserve status without the key, URL or response body")

    assert api("PUT", SETTINGS, {"tmdb_configured": True, "tmdb_api_key": "   "}, raw=True)[0] == 400
    edit.click()
    field.fill("    ")
    save.click()
    expect(page.get_by_role("alert")).to_contain_text("Enter a TMDB")
    page.get_by_role("button", name="Cancel", exact=True).click()
    check_reply(api, True)
    with ThreadPoolExecutor(max_workers=1) as executor:
        first = executor.submit(api, "GET", SEARCH + "Held", token=member)
        try:
            assert held.wait(60)
            store(token)
            assert api("GET", SEARCH + "New", token=member)[0]["title"] == "New"
            assert ("Held", "key") in calls and ("New", "token") in calls
        finally:
            release.set()
        assert first.result(timeout=60)[0]["title"] == "Held"
    browser.close()
    print("[ok] A new member search used the replacement bearer token while a key-based request was still open")


def clear_settings(ctx, calls):
    api = ctx["api"]
    check_reply(api, True)
    assert api("GET", SEARCH + "Restart")[0]["title"] == "Restart" and calls[-1] == ("Restart", "token")
    browser, page, _ = sign_in(ctx, "remove-provider")
    go(page, "admin", "settings")
    edit = page.get_by_test_id("admin-edit-tmdb")
    edit.click()
    expect(page.get_by_test_id("admin-tmdb-input")).to_have_value("")
    capture(page, page.get_by_role("dialog"), "tmdb-key")
    clear = page.get_by_test_id("admin-tmdb-remove")
    clear.press("Enter")
    dialog = page.get_by_test_id("admin-tmdb-remove-dialog")
    capture(page, dialog, "tmdb-remove")
    dialog.get_by_role("button", name="Cancel").click()
    check_reply(api, True)
    edit.click()
    clear.click()
    page.get_by_test_id("admin-tmdb-remove-confirm").press("Enter")
    expect(edit).to_have_text("Set key")
    check_reply(api, False)
    browser.close()


def run():
    key, token = secrets.token_hex(16), secrets.token_urlsafe(75)
    with tempfile.TemporaryDirectory(dir=os.environ.get("PRISM_TEST_DATA_DIR")) as folder, provider(key, token) as origin:
        root = Path(folder)
        endpoint, calls, held, release = origin
        env = {k: v for k, v in os.environ.items() if not k.startswith("PRISM_") and k != "DATABASE_URL"}
        env["PRISM_TMDB_API_BASE_URL"] = endpoint
        media = root / "empty"
        media.mkdir()
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(headless=True)
            for step in ("configure", "remove", "restart", "environment"):
                if step == "environment":
                    env["PRISM_TMDB_API_KEY"] = key
                path = root / f"{step}.log"
                worker, log, base = start_worker(env, root / "data", path)
                try:
                    api = Api(base)
                    ctx = {"api": api, "browser": browser, "base": base, "page_errors": []}
                    if step == "configure":
                        add_library(api, media)
                        change_settings(ctx, key, token, calls, held, release)
                    else:
                        api.token = login(api, "admin")
                        if step == "remove":
                            clear_settings(ctx, calls)
                        elif step == "restart":
                            check_reply(api, False)
                            count = len(calls)
                            assert api("GET", SEARCH + "Off", raw=True)[0] == 400 and len(calls) == count
                            # Save a different credential to exercise environment precedence on startup.
                            api("PUT", SETTINGS, {"tmdb_configured": True, "tmdb_api_key": token})
                            assert api("GET", SEARCH + "Before")[0]["title"] == "Before"
                            assert calls[-1] == ("Before", "token")
                        else:
                            check_reply(api, True)
                            assert api("GET", SEARCH + "Override")[0]["title"] == "Override"
                            assert calls[-1] == ("Override", "key")
                    assert not ctx["page_errors"]
                finally:
                    stop_worker(worker, log)
                assert worker.returncode == 0
                assert all(secret.encode() not in path.read_bytes() for secret in (key, token)), "credential in worker log"
            browser.close()
        print("[ok] Replacement, cancelled and confirmed removal, restart without a key and environment override")


if __name__ == "__main__":
    run()
