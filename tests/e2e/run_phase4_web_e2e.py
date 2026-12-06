#!/usr/bin/env python3
"""Headless Playwright E2E for Prism Phase 4 (Part A).

One live prism-worker (embedded web UI, temp data dir, every online catalog pointed nowhere)
and headless Chromium. Each section is a function; `PRISM_P4_ONLY=metrics,comics` runs a
subset while iterating.

  * metrics: an admin turns Prometheus metrics on in Settings, copies the token from the dialog
    (shown once), scrapes /metrics with it (401 without), rotates it and turns metrics off (404).
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from playwright.sync_api import sync_playwright  # noqa: E402

from run_phase2_web_e2e import pick_free_port  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
ADMIN_PASSWORD = "prism-p4-pass-123"


class Api:
    def __init__(self, base: str, token: str | None = None):
        self.base = base
        self.token = token

    def __call__(self, method: str, path: str, body=None, token: str | None = None, raw: bool = False):
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(f"{self.base}{path}", data=data, method=method)
        if data is not None:
            req.add_header("Content-Type", "application/json")
        tok = token or self.token
        if tok:
            req.add_header("Authorization", f"Bearer {tok}")
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                payload = r.read()
                if raw:
                    return r.status, dict(r.headers), payload
                return json.loads(payload) if payload else None
        except urllib.error.HTTPError as e:
            if raw:
                return e.code, dict(e.headers), e.read()
            raise RuntimeError(f"{method} {path} -> {e.code}: {e.read()[:300]!r}") from None


def scrape(base: str, token: str | None):
    req = urllib.request.Request(f"{base}/metrics")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace")


def go(page, mode, section=None):
    page.get_by_test_id(f"nav-{mode}").click()
    page.locator(f'[data-testid="desktop-sidebar"][data-mode="{mode}"]').wait_for(timeout=5000)
    if section and section != page.get_by_test_id(f"nav-{mode}").get_attribute("data-section"):
        page.get_by_test_id(f"{mode}-sub-{section}").click()


def shot(ctx, page, name):
    """Screenshots for review when PRISM_P4_SHOTS names a folder (light and dark)."""
    out = os.environ.get("PRISM_P4_SHOTS")
    if not out:
        return
    Path(out).mkdir(parents=True, exist_ok=True)
    size = page.viewport_size
    for device, viewport in (("desktop", size), ("phone", {"width": 390, "height": 844})):
        page.set_viewport_size(viewport)
        for scheme in ("light", "dark"):
            page.emulate_media(color_scheme=scheme)
            page.wait_for_timeout(400)
            page.screenshot(path=str(Path(out) / f"p4-{device}-{name}-{scheme}.png"))
    page.set_viewport_size(size)
    page.emulate_media(color_scheme="light")
    page.wait_for_timeout(300)


# ---- Sections ----------------------------------------------------------------------------------


def section_metrics(ctx):
    page, base = ctx["admin_page"], ctx["base"]
    status, _ = scrape(base, None)
    assert status == 404, f"metrics should be off by default, got {status}"

    go(page, "admin", "settings")
    page.get_by_test_id("metrics-state").wait_for()
    assert page.get_by_test_id("metrics-state").inner_text() == "Off"
    page.get_by_test_id("admin-edit-metrics").click()
    page.get_by_test_id("metrics-turn-on").click()
    token_input = page.get_by_test_id("metrics-token")
    token_input.wait_for()
    token = token_input.input_value()
    assert len(token) >= 32, token
    config = page.get_by_test_id("metrics-config").inner_text()
    assert f"credentials: {token}" in config and "job_name: prism" in config, config
    assert page.get_by_test_id("metrics-state").inner_text() == "On"
    shot(ctx, page, "metrics-dialog")

    status, _ = scrape(base, None)
    assert status == 401, status
    status, body = scrape(base, token)
    assert status == 200, status
    assert "prism_build_info" in body and 'route="/api/v1/admin/settings/metrics"' in body, body[:2000]
    print("[ok] Metrics: turned on in Settings, token shown once and in the sample config; 401 without it, 200 with it")

    page.get_by_test_id("metrics-rotate").click()
    page.wait_for_function(
        "(old) => document.querySelector('[data-testid=\"metrics-token\"]')?.value !== old", arg=token
    )
    new_token = token_input.input_value()
    assert scrape(base, token)[0] == 401 and scrape(base, new_token)[0] == 200
    page.get_by_test_id("metrics-turn-off").click()
    page.get_by_test_id("metrics-dialog").wait_for(state="detached")
    page.wait_for_function("() => document.querySelector('[data-testid=\"metrics-state\"]')?.textContent === 'Off'")
    assert scrape(base, new_token)[0] == 404
    print("[ok] Metrics: a new token retires the old one; turning off answers 404")


SECTIONS = [
    ("metrics", section_metrics),
]


# ---- Harness -----------------------------------------------------------------------------------


def main():
    worker_bin = ROOT / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit("build the worker first: cargo build --bin prism-worker")
    only = {s for s in os.environ.get("PRISM_P4_ONLY", "").split(",") if s}
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p4-e2e-", dir=os.environ.get("PRISM_TEST_DATA_DIR")))
    data_dir = tmp_dir / "worker-data"
    worker_log = tmp_dir / "worker.log"
    worker_proc = None
    log_fh = None
    ok = False
    try:
        port = pick_free_port()
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{port}"
        env["PRISM_DATA_DIR"] = str(data_dir)
        # Tests never call the real catalogs.
        for svc in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "DEEZER", "ITUNES", "TVMAZE"):
            env[f"PRISM_{svc}_API_BASE_URL"] = "http://127.0.0.1:9"
        log_fh = open(worker_log, "wb")
        worker_proc = subprocess.Popen([str(worker_bin)], env=env, stdout=log_fh, stderr=subprocess.STDOUT)
        base = f"http://127.0.0.1:{port}"
        for _ in range(120):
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
            "password": ADMIN_PASSWORD, "worker_display_name": "Phase 4 E2E",
        })
        api.token = auth["access_token"]

        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True)
            bctx = browser.new_context(viewport={"width": 1400, "height": 900})
            page = bctx.new_page()
            page.on("console", lambda m: print(f"[admin:{m.type}] {m.text}") if m.type == "error" else None)
            page.goto(base, wait_until="networkidle")
            page.get_by_test_id("auth-username").fill("admin")
            page.get_by_test_id("auth-password").fill(ADMIN_PASSWORD)
            page.get_by_test_id("auth-submit").click()
            page.get_by_test_id("watch-tab").wait_for(timeout=15_000)

            ctx = {"base": base, "api": api, "browser": browser, "admin_page": page, "tmp": tmp_dir}
            for name, fn in SECTIONS:
                if only and name not in only:
                    continue
                print(f"=== {name} ===")
                fn(ctx)
            browser.close()
        ok = True
        print("PHASE 4 PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        if log_fh:
            log_fh.close()
        if not ok and worker_log.exists():
            print("[debug] worker log tail:\n" + worker_log.read_bytes()[-6000:].decode(errors="replace"))
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 4 E2E worker and temp files cleaned up")


if __name__ == "__main__":
    main()
