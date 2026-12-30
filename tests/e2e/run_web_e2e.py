#!/usr/bin/env python3
"""Headless Playwright E2E test for Prism Phase 1 (Web UI embedded in prism-worker)."""

import http.server
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright

from player_ui import open_video_settings

TINY_PNG = bytes([
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
    0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
    0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
])


def go(page, mode, section=None):
    page.get_by_test_id(f"nav-{mode}").click()
    page.locator(f'[data-testid="desktop-sidebar"][data-mode="{mode}"]').wait_for(timeout=5000)
    if section and section != page.get_by_test_id(f"nav-{mode}").get_attribute("data-section"):
        page.get_by_test_id(f"{mode}-sub-{section}").click()


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def start_mock_tmdb(port: int):
    base = f"http://127.0.0.1:{port}"

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format, *args):
            pass

        def _json(self, obj):
            body = json.dumps(obj).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            parsed = urllib.parse.urlparse(self.path)
            qs = urllib.parse.parse_qs(parsed.query)
            if parsed.path.startswith("/img/"):
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(TINY_PNG)))
                self.end_headers()
                self.wfile.write(TINY_PNG)
                return
            if parsed.path == "/search/movie":
                q = (qs.get("query", [""])[0]).lower()
                results = []
                if "big buck bunny" in q:
                    results.append({
                        "id": 10378, "title": "Big Buck Bunny",
                        "overview": "Blender Open Movie public-domain comedy.",
                        "release_date": "2008-04-10",
                        "poster_path": f"{base}/img/bbb.png",
                        "backdrop_path": f"{base}/img/bbb.png",
                        "popularity": 50.0,
                    })
                elif "night of the living dead" in q:
                    results.append({
                        "id": 10331, "title": "Night of the Living Dead",
                        "overview": "Classic 1968 public-domain horror film.",
                        "release_date": "1968-10-01",
                        "poster_path": f"{base}/img/notld.png",
                        "backdrop_path": f"{base}/img/notld.png",
                        "popularity": 45.0,
                    })
                self._json({"results": results})
                return
            if parsed.path == "/search/tv":
                q = (qs.get("query", [""])[0]).lower()
                results = []
                if "sherlock holmes" in q:
                    results.append({
                        "id": 4999, "name": "Sherlock Holmes",
                        "overview": "Classic 1954 detective television series.",
                        "first_air_date": "1954-10-18",
                        "poster_path": f"{base}/img/sh.png",
                        "backdrop_path": f"{base}/img/sh.png",
                        "popularity": 30.0,
                    })
                self._json({"results": results})
                return
            if parsed.path.startswith("/movie/"):
                mid = parsed.path.split("/")[-1]
                if mid == "10378":
                    self._json({
                        "id": 10378, "title": "Big Buck Bunny", "original_title": "Big Buck Bunny",
                        "overview": "Blender Open Movie public-domain comedy.",
                        "release_date": "2008-04-10", "runtime": 10, "vote_average": 7.4,
                        "tagline": "Open Movie", "poster_path": f"{base}/img/bbb.png",
                        "backdrop_path": f"{base}/img/bbb.png", "genres": [{"name": "Animation"}],
                    })
                else:
                    self._json({
                        "id": 10331, "title": "Night of the Living Dead",
                        "original_title": "Night of the Living Dead",
                        "overview": "Classic 1968 public-domain horror film.",
                        "release_date": "1968-10-01", "runtime": 96, "vote_average": 7.6,
                        "tagline": "Classic", "poster_path": f"{base}/img/notld.png",
                        "backdrop_path": f"{base}/img/notld.png", "genres": [{"name": "Horror"}],
                    })
                return
            if "/season/" in parsed.path:
                self._json({
                    "id": 9001, "name": "The Case of the Cunningham Heritage",
                    "overview": "Sherlock investigates.", "air_date": "1954-10-18",
                    "season_number": 1, "episode_number": 1, "runtime": 27,
                    "still_path": f"{base}/img/sh.png",
                })
                return
            if parsed.path.startswith("/tv/"):
                self._json({
                    "id": 4999, "name": "Sherlock Holmes", "original_name": "Sherlock Holmes",
                    "overview": "Classic 1954 detective television series.",
                    "first_air_date": "1954-10-18", "vote_average": 7.8, "status": "Ended",
                    "poster_path": f"{base}/img/sh.png", "backdrop_path": f"{base}/img/sh.png",
                    "genres": [{"name": "Mystery"}],
                })
                return
            self.send_response(404)
            self.end_headers()

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    return srv


def main():
    repo_root = Path(__file__).resolve().parents[2]
    work_dir = Path(tempfile.mkdtemp(prefix="prism-e2e-"))
    media_dir = work_dir / "media"
    data_dir = work_dir / "worker-data"
    tmdb_port = pick_free_port()
    worker_port = pick_free_port()
    worker_url = f"http://127.0.0.1:{worker_port}"

    tmdb_srv = start_mock_tmdb(tmdb_port)
    worker_proc = None

    try:
        subprocess.run(
            ["bash", str(repo_root / "tests/fixtures/generate_fixtures.sh"), str(media_dir)],
            check=True,
        )

        env = os.environ.copy()
        env["PRISM_TMDB_API_BASE_URL"] = f"http://127.0.0.1:{tmdb_port}"
        # Keyless catalogs point nowhere: tests never call the real services.
        for _svc in ("DEEZER", "ITUNES", "TVMAZE", "AUDIBLE", "LRCLIB"):
            env[f"PRISM_{_svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        worker_bin = repo_root / "target/debug/prism-worker"
        worker_proc = subprocess.Popen(
            [
                str(worker_bin),
                "--bind", f"127.0.0.1:{worker_port}",
                "--data-dir", str(data_dir),
                "--display-name", "E2E Prism Worker",
            ],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        # Wait until worker is serving /api/v1/info
        deadline = time.time() + 180
        while time.time() < deadline:
            try:
                with urllib.request.urlopen(f"{worker_url}/api/v1/info", timeout=1) as resp:
                    if resp.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("prism-worker did not start in time")

        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True, args=["--disable-gpu"])
            page = browser.new_page()
            # Resume on launch and first-run setup (Phase 6) have their own E2E; this suite sets the
            # server up from Admin, so it starts plain.
            page.add_init_script(
                "try { localStorage.setItem('prism_resume_on_launch', 'off');"
                " localStorage.setItem('prism_setup_done:' + location.origin, 'e2e'); } catch {}"
            )

            # 1. Load embedded Web UI directly from prism-worker & bootstrap admin
            page.goto(worker_url, wait_until="networkidle")
            page.get_by_test_id("auth-username").fill("admin")
            page.get_by_test_id("auth-display-name").fill("Admin")
            page.get_by_test_id("auth-password").fill("prism-e2e-pass")
            page.get_by_test_id("auth-submit").click()

            page.get_by_test_id("watch-tab").wait_for(timeout=10000)
            footer = page.get_by_role("complementary").filter(has=page.get_by_test_id("desktop-sidebar"))
            # One account button in the sidebar footer: its menu names who's browsing, opens
            # Settings, and signs out.
            footer.get_by_test_id("profile-switcher-btn").click()
            page.get_by_test_id("profile-menu-header").wait_for()
            assert page.get_by_test_id("sign-out-btn").is_visible()
            page.get_by_test_id("open-settings-btn").click()
            page.get_by_test_id("settings-general").wait_for(timeout=5000)
            assert page.get_by_test_id("page-title").inner_text() == "General"
            page.get_by_test_id("settings-sub-import").wait_for(timeout=5000)
            # Sample the real transitions at fixed times rather than racing the frame clock.
            motion = page.get_by_test_id("desktop-sidebar").evaluate('''async sidebar => {
                const button = sidebar.querySelector('[data-testid="nav-listen"]');
                button.click();
                await new Promise(requestAnimationFrame);
                const animations = sidebar.getAnimations({subtree: true});
                const samples = [0, 0.5, 1].map(fraction => {
                    for (const animation of animations) {
                        animation.pause();
                        animation.currentTime = fraction * animation.effect.getTiming().duration;
                    }
                    return button.getBoundingClientRect().top;
                });
                for (const animation of animations) animation.finish();
                return {samples, properties: animations.map(animation => animation.transitionProperty)};
            }''')
            start, middle, end = motion["samples"]
            assert start > middle > end and middle - end < start - middle, motion
            assert "color" in motion["properties"], motion
            go(page, "listen", "queue")
            # WebKit can report offline while a LAN worker still answers. Simulate an actual
            # failure too: the first page must offer a retry even without an online event.
            movies = "**/api/v1/watch/movies*"
            page.route(movies, lambda route: route.fulfill(status=503))
            page.evaluate("window.dispatchEvent(new Event('offline'))")
            go(page, "watch", "movies")
            page.get_by_role("alert").filter(has_text="HTTP 503").wait_for(timeout=10000)
            page.unroute(movies)
            page.get_by_test_id("catalog-retry").click()
            page.get_by_role("heading", name="No movies", exact=True).wait_for()
            page.evaluate("window.dispatchEvent(new Event('online'))")
            go(page, "listen")
            assert page.get_by_test_id("nav-listen").get_attribute("aria-current") == "page"
            assert page.get_by_test_id("listen-sub-music").count() == 0
            assert page.get_by_test_id("nav-watch").get_attribute("aria-expanded") == "false"
            assert page.get_by_test_id("watch-sub-movies").evaluate("el => !!el.closest('[inert]')")
            page.set_viewport_size({"width": 320, "height": 720})
            page.get_by_test_id("bottom-tab-bar").wait_for()
            assert page.locator("header").get_by_test_id("profile-switcher-btn").is_visible()
            page.get_by_test_id("mode-switch").click()
            page.get_by_test_id("nav-watch").click()
            assert page.get_by_test_id("watch-sub-movies").get_attribute("aria-current") == "page"
            page.set_viewport_size({"width": 1280, "height": 800})
            go(page, "watch")
            assert page.get_by_test_id("nav-watch").get_attribute("aria-current") == "page"
            assert page.get_by_test_id("watch-sub-home").count() == 0

            # 2. Configure TMDB key, Local Mixed Source & Library via Admin Console
            go(page, "admin", "settings")
            page.get_by_test_id("admin-edit-tmdb").click()
            page.get_by_test_id("admin-tmdb-input").fill("mock-tmdb-key")
            page.get_by_test_id("admin-tmdb-save").click()
            page.get_by_text("Configured").wait_for(timeout=5000)

            assert page.get_by_test_id("admin-sub-storage").count() == 0, "storage is managed per library"
            page.get_by_test_id("admin-sub-libraries").click()
            page.get_by_test_id("admin-add-library").click()
            page.get_by_test_id("admin-lib-name").fill("Everything")
            page.get_by_test_id("admin-lib-submit").click()
            page.get_by_test_id("admin-library-dialog").wait_for(state="detached", timeout=10000)
            # A new library opens on its page, where its storage is added (and scanned).
            page.get_by_test_id("library-page").wait_for(timeout=10000)
            page.get_by_test_id("library-add-source").click()
            page.get_by_test_id("admin-source-name").fill("Local Mixed")
            page.get_by_test_id("admin-source-root").fill(str(media_dir))
            page.get_by_test_id("admin-source-submit").click()
            page.get_by_test_id("source-row-Local Mixed").wait_for(timeout=10000)
            # The library's activity fills in live (no reload) while the new storage is scanned
            # and its files read: rows that spin, wait in line, or finish with a check.
            activity = page.get_by_test_id("library-activity")
            activity.wait_for(timeout=5000)
            activity.locator('[data-testid^="activity-row-"]').first.wait_for(timeout=15000)
            page.wait_for_function(
                """() => [...document.querySelectorAll('[data-testid="library-activity"] [data-testid^="activity-row-"]')]
                    .some(r => /Scanning|Reading the file|Identifying|Looking up|Measuring|Finding|Fingerprinting/.test(r.textContent))""",
                timeout=15000,
            )
            # A chosen color tints the page.
            accent = "getComputedStyle(document.documentElement).getPropertyValue('--accent').trim()"
            before = page.evaluate(accent)
            page.get_by_test_id("library-edit").click()
            page.get_by_test_id("appearance-color-ef4444").click()
            page.get_by_test_id("appearance-save").click()
            page.get_by_test_id("appearance-dialog").wait_for(state="detached", timeout=10000)
            page.wait_for_function(f"{accent} !== {before!r}", timeout=5000)
            # Back on the grid, the card shows what the scan found.
            page.get_by_test_id("detail-back").click()
            page.locator('[data-testid="library-card-stats-Everything"]', has_text="items").wait_for(timeout=10000)
            page.wait_for_function(
                "!document.querySelector('[data-testid=\"library-card-stats-Everything\"]').textContent.startsWith('0 B')",
                timeout=15000,
            )

            # 3. Switch to Watch tab and verify auto-identified Movies & TV Shows appear!
            go(page, "watch", "home")
            page.get_by_test_id("media-card-Big Buck Bunny").wait_for(timeout=15000)
            page.get_by_test_id("media-card-Sherlock Holmes").wait_for(timeout=15000)

            # 4. Play Big Buck Bunny in Cinema Player
            # A card opens the title's page; its play button starts the player.
            page.get_by_test_id("media-card-Big Buck Bunny").click(position={"x": 12, "y": 12})
            page.get_by_test_id("movie-page").wait_for(timeout=10000)
            page.get_by_test_id("detail-title").filter(has_text="Big Buck Bunny").wait_for(timeout=10000)
            page.get_by_test_id("detail-play-btn").click()
            page.get_by_test_id("video-player-modal").wait_for(timeout=10000)
            open_video_settings(page)
            page.get_by_test_id("playback-delivery-badge").wait_for(timeout=10000)
            page.get_by_test_id("close-player-btn").click()

            # 5. Open Pending tab -> verify mystery_clip_01.mp4 is listed -> manually identify via cover-art modal!
            go(page, "settings", "import")
            # Import opens on the activity: what's running or queued, else that all is done.
            page.get_by_test_id("activity-section").wait_for(timeout=5000)
            page.wait_for_function(
                """() => !!document.querySelector('[data-testid="activity-section"] [data-testid^="activity-row-"], [data-testid="activity-idle"]')""",
                timeout=10000,
            )
            page.get_by_test_id("pending-row-mystery_clip_01.mp4").wait_for(timeout=10000)
            page.get_by_test_id("pending-identify-mystery_clip_01.mp4").click()
            # The search starts from the parsed title, not the raw file name.
            prefill = page.get_by_test_id("identify-search-input").input_value()
            assert prefill and ".mp4" not in prefill and "_" not in prefill, prefill
            page.get_by_test_id("identify-search-input").fill("Night of the Living Dead")
            page.get_by_test_id("identify-search-btn").click()
            page.get_by_test_id("identify-result-10331").click()

            # Verify Night of the Living Dead now appears in Watch!
            go(page, "watch", "home")
            page.get_by_test_id("media-card-Night of the Living Dead").wait_for(timeout=10000)

            # 6. Open Import All -> select mystery_clip_01.mp4 -> verify warning banner -> resolve -> upload!
            go(page, "settings", "import")
            page.get_by_test_id("import-file-input").set_input_files(
                str(media_dir / "Unsorted/mystery_clip_01.mp4")
            )
            page.get_by_test_id("unidentified-warning-banner").wait_for(timeout=10000)
            page.get_by_test_id("import-resolve-mystery_clip_01.mp4").click()
            page.get_by_test_id("identify-search-input").fill("Night of the Living Dead")
            page.get_by_test_id("identify-search-btn").click()
            page.get_by_test_id("identify-result-10331").click()
            page.get_by_test_id("start-import-upload-btn").click()
            page.get_by_test_id("import-done-mystery_clip_01.mp4").wait_for(timeout=15000)

            go(page, "settings", "general")
            page.get_by_test_id("settings-general").wait_for(timeout=5000)
            # Theme: System follows the device live; Light and Dark stick across a reload.
            theme = lambda: page.evaluate("document.documentElement.dataset.theme")
            bg = lambda: page.evaluate("getComputedStyle(document.body).backgroundColor")
            page.emulate_media(color_scheme="dark")
            page.wait_for_function("document.documentElement.dataset.theme === 'dark'", timeout=3000)
            page.emulate_media(color_scheme="light")
            page.wait_for_function("document.documentElement.dataset.theme === 'light'", timeout=3000)
            assert bg() != "rgb(9, 9, 11)", bg()
            page.get_by_test_id("settings-theme-dark").click()
            assert theme() == "dark" and bg() == "rgb(9, 9, 11)", (theme(), bg())
            page.reload(wait_until="networkidle")
            assert theme() == "dark", theme()
            go(page, "settings", "general")
            page.get_by_test_id("settings-general").wait_for(timeout=5000)
            assert page.get_by_test_id("settings-theme-dark").get_attribute("aria-checked") == "true"
            page.get_by_test_id("settings-theme-system").click()
            assert theme() == "light", theme()
            page.emulate_media(color_scheme="dark")
            page.wait_for_function("document.documentElement.dataset.theme === 'dark'", timeout=3000)
            print("[ok] Theme: System follows the device, Dark survives a reload")

            browser.close()
        print("PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if worker_proc is not None:
            worker_proc.send_signal(signal.SIGINT)
            try:
                worker_proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
                worker_proc.wait()
        tmdb_srv.shutdown()
        shutil.rmtree(work_dir, ignore_errors=True)


if __name__ == "__main__":
    main()
