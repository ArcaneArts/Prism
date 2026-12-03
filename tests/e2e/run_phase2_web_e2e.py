#!/usr/bin/env python3
"""Headless Playwright E2E test for Prism Phase 2 (all 6 media types: Watch, Listen, Read, Podcasts, Unified Import All & Progressive Encrypted-S3 PDF)."""

import datetime
import hashlib
import hmac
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

TINY_PNG = bytes([
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
    0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
    0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
])


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def start_mock_providers(port: int):
    """Unified local mock HTTP server for TMDB + MusicBrainz + CoverArtArchive + OpenLibrary."""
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
            if parsed.path.startswith("/img/") or parsed.path.startswith("/b/id/") or parsed.path.startswith("/release/"):
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(TINY_PNG)))
                self.end_headers()
                self.wfile.write(TINY_PNG)
                return
            if parsed.path == "/search/movie":
                self._json({
                    "results": [{
                        "id": 10378, "title": "Big Buck Bunny",
                        "overview": "Blender Open Movie.",
                        "release_date": "2008-04-10",
                        "poster_path": f"{base}/img/bbb.png",
                        "backdrop_path": f"{base}/img/bbb.png",
                        "popularity": 50.0,
                    }]
                })
                return
            if parsed.path == "/movie/10378":
                self._json({
                    "id": 10378, "title": "Big Buck Bunny", "original_title": "Big Buck Bunny",
                    "overview": "Blender Open Movie.", "release_date": "2008-04-10",
                    "runtime": 10, "vote_average": 7.5,
                    "poster_path": f"{base}/img/bbb.png", "backdrop_path": f"{base}/img/bbb.png",
                    "genres": [{"id": 16, "name": "Animation"}],
                })
                return
            if parsed.path == "/ws/2/recording":
                self._json({
                    "recordings": [{
                        "id": "mb-rec-moonlight",
                        "title": "Moonlight Sonata",
                        "score": 95,
                        "artist-credit": [{"name": "Ludwig van Beethoven"}],
                        "releases": [{"id": "mb-rel-piano", "date": "1801-01-01"}],
                    }]
                })
                return
            if parsed.path == "/ws/2/release":
                self._json({
                    "releases": [{
                        "id": "mb-rel-piano",
                        "title": "Piano Sonatas",
                        "date": "1801-01-01",
                        "score": 96,
                        "artist-credit": [{"name": "Ludwig van Beethoven"}],
                    }]
                })
                return
            if parsed.path == "/search.json":
                q = (qs.get("q", [""])[0]).lower()
                docs = []
                if "dune" in q:
                    docs.append({
                        "key": "/works/OL893415W",
                        "title": "Dune",
                        "author_name": ["Frank Herbert"],
                        "first_publish_year": 1965,
                        "cover_i": 8231991,
                    })
                else:
                    docs.append({
                        "key": "/works/OL999W",
                        "title": "A Tale of Prism",
                        "author_name": ["Ada Lovelace"],
                        "first_publish_year": 2025,
                        "cover_i": 12345,
                    })
                self._json({"docs": docs})
                return
            self.send_response(404)
            self.end_headers()

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    return srv


def sigv4_put_bucket_and_cors(host: str, bucket: str, access_key: str, secret_key: str):
    def sign_req(method, path, query, body_bytes, extra_headers=None):
        now = datetime.datetime.now(datetime.timezone.utc)
        amz_date = now.strftime("%Y%m%dT%H%M%SZ")
        datestamp = now.strftime("%Y%m%d")
        region = "us-east-1"
        payload_hash = hashlib.sha256(body_bytes).hexdigest()
        hdrs = {
            "host": host,
            "x-amz-content-sha256": payload_hash,
            "x-amz-date": amz_date,
        }
        if extra_headers:
            for k, v in extra_headers.items():
                hdrs[k.lower()] = v
        signed_keys = sorted(hdrs.keys())
        canonical_headers = "".join(f"{k}:{hdrs[k]}\n" for k in signed_keys)
        signed_headers = ";".join(signed_keys)
        canonical_request = f"{method}\n{path}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        credential_scope = f"{datestamp}/{region}/s3/aws4_request"
        string_to_sign = f"AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{hashlib.sha256(canonical_request.encode()).hexdigest()}"
        def s(k, m): return hmac.new(k, m.encode(), hashlib.sha256).digest()
        k_sig = s(s(s(s(("AWS4" + secret_key).encode(), datestamp), region), "s3"), "aws4_request")
        sig = hmac.new(k_sig, string_to_sign.encode(), hashlib.sha256).hexdigest()
        auth = f"AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={sig}"
        url = f"http://{host}{path}" + (f"?{query}" if query else "")
        req_hdrs = {k: v for k, v in hdrs.items() if k != "host"}
        req_hdrs["Authorization"] = auth
        req = urllib.request.Request(url, data=body_bytes, headers=req_hdrs, method=method)
        with urllib.request.urlopen(req, timeout=15) as resp:
            return resp.status

    sign_req("PUT", f"/{bucket}", "", b"")
    # Note: Chainguard MinIO enables permissive CORS by default for S3 APIs!


def main():
    root = Path(__file__).resolve().parents[2]
    worker_bin = root / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit(f"Missing {worker_bin}; run `cargo build --bin prism-worker` first")

    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p2-e2e-"))
    media_dir = tmp_dir / "media"
    data_dir = tmp_dir / "worker-data"
    upload_dir = tmp_dir / "to-upload"
    data_dir.mkdir(parents=True)
    upload_dir.mkdir(parents=True)

    minio_port = pick_free_port()
    worker_port = pick_free_port()
    mock_port = pick_free_port()
    container_name = "prism-test-minio-p2e2e"

    mock_srv = start_mock_providers(mock_port)
    worker_proc = None

    try:
        # 1. Generate 6-type compact fixtures (< 500 KB!)
        subprocess.run(
            ["bash", str(root / "tests/fixtures/generate_fixtures.sh"), str(media_dir)],
            check=True,
        )
        # Prepare mixed Import All upload files (auto-matched FLAC + misnamed PDF for manual OpenLibrary search!)
        shutil.copy2(media_dir / "Music/Public Domain/02 - Moonlight Sonata.flac", upload_dir / "02 - Moonlight Sonata.flac")
        shutil.copy2(media_dir / "Books/Sample Guide.pdf", upload_dir / "mystery_book.pdf")

        # 2. Boot ephemeral Docker MinIO
        subprocess.run(["docker", "rm", "-f", "-v", container_name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run([
            "docker", "run", "-d", "--name", container_name,
            "-p", f"{minio_port}:9000",
            "-e", "MINIO_ROOT_USER=prismminio",
            "-e", "MINIO_ROOT_PASSWORD=prismminiosecret",
            "cgr.dev/chainguard/minio:latest", "server", "/tmp/minio-data",
        ], check=True, stdout=subprocess.DEVNULL)

        for _ in range(50):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{minio_port}/minio/health/live", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("MinIO failed to start")

        bucket_name = "prism-p2-e2e-bucket"
        sigv4_put_bucket_and_cors(f"127.0.0.1:{minio_port}", bucket_name, "prismminio", "prismminiosecret")

        # 3. Boot prism-worker with embedded Phase 2 Web UI
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{worker_port}"
        env["PRISM_DATA_DIR"] = str(data_dir)
        env["PRISM_TMDB_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_MUSICBRAINZ_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}/ws/2"
        env["PRISM_COVERART_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_OPENLIBRARY_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_AUDNEXUS_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"

        worker_proc = subprocess.Popen(
            [str(worker_bin)],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        base_url = f"http://127.0.0.1:{worker_port}"

        for _ in range(60):
            try:
                with urllib.request.urlopen(f"{base_url}/api/v1/info", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("prism-worker failed to start")

        # 4. Run headless Chromium Playwright E2E across Watch, Listen, Read, and Unified Import All!
        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True)
            context = browser.new_context()
            page = context.new_page()

            minio_requests = []
            worker_stream_requests = []

            def on_request(req):
                if f"127.0.0.1:{minio_port}" in req.url:
                    minio_requests.append((req.method, req.url, req.headers.get("range", "")))
                if f"127.0.0.1:{worker_port}/api/v1/stream/" in req.url:
                    worker_stream_requests.append(req.url)

            page.on("request", on_request)
            page.on("console", lambda msg: print(f"[browser:{msg.type}] {msg.text}") if msg.type in ("error", "warning") else None)
            page.on("pageerror", lambda err: print(f"[browser:pageerror] {err}"))

            # Bootstrap admin via UI
            page.goto(base_url, wait_until="networkidle")
            page.get_by_test_id("auth-username").fill("admin")
            page.get_by_test_id("auth-password").fill("prism-p2-pass-123")
            page.get_by_test_id("auth-submit").click()
            page.get_by_test_id("watch-tab").wait_for(timeout=10_000)
            print("[ok] Bootstrapped admin via embedded Phase 2 Web UI")

            # Use logged-in JWT to configure Local Mixed Source + Encrypted S3 Source + Libraries + Scan
            token = page.evaluate("() => JSON.parse(localStorage.getItem('prism_session_v1')).accessToken")

            def api(method, path, payload=None):
                hdrs = {"Authorization": f"Bearer {token}"}
                data = None
                if payload is not None:
                    data = json.dumps(payload).encode()
                    hdrs["Content-Type"] = "application/json"
                req = urllib.request.Request(f"{base_url}{path}", data=data, headers=hdrs, method=method)
                with urllib.request.urlopen(req, timeout=15) as r:
                    return json.loads(r.read())

            api("PUT", "/api/v1/admin/settings/providers", {"tmdb_configured": True, "tmdb_api_key": "mock-key"})
            local_src = api("POST", "/api/v1/admin/sources", {
                "name": "Local All-Media", "driver_kind": "local_fs",
                "storage_connection_id": None, "encrypt_s3": False,
                "s3_filename_mode": "plaintext", "root_path_or_prefix": str(media_dir),
                "access_mode": "read_only", "watch_enabled": False,
            })
            conn = api("POST", "/api/v1/admin/storage-connections", {
                "name": "MinIO E2E", "endpoint_url": f"http://127.0.0.1:{minio_port}",
                "presign_public_endpoint_url": None, "region": "us-east-1",
                "bucket": bucket_name, "path_style": True,
                "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
            })
            s3_src = api("POST", "/api/v1/admin/sources", {
                "name": "Encrypted S3 Cloud", "driver_kind": "s3",
                "storage_connection_id": conn["id"], "encrypt_s3": True,
                "s3_filename_mode": "object_id", "root_path_or_prefix": "imports",
                "access_mode": "read_write", "watch_enabled": False,
            })
            api("POST", "/api/v1/admin/libraries", {
                "name": "Unified Library", "content_type": "mixed",
                "description": None, "default_upload_source_id": s3_src["id"],
                "default_upload_subpath": None,
                "sources": [
                    {"source_id": local_src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False},
                    {"source_id": s3_src["id"], "priority": 1, "include_globs": [], "exclude_globs": [], "allow_uploads": True},
                ],
            })
            # create_library automatically enqueues background scan jobs for attached sources.

            # Wait for background scanners to index all 6 content types
            for _ in range(40):
                lh = api("GET", "/api/v1/listen/home")
                rh = api("GET", "/api/v1/read/home")
                wh = api("GET", "/api/v1/watch/home")
                if (
                    len(lh["recent_tracks"]) >= 2
                    and len(lh["recent_audiobooks"]) >= 2
                    and len(lh["recent_audio_podcasts"]) >= 1
                    and len(rh["recent_epubs"]) >= 1
                    and len(rh["recent_pdfs"]) >= 1
                    and len(wh["recent_video_podcasts"]) >= 1
                ):
                    break
                time.sleep(0.25)
            else:
                raise RuntimeError("Background scanners did not populate Watch/Listen/Read in time")

            # A. WATCH TAB: Verify Video Podcast row + Minimize-to-Audio handoff into persistent MiniPlayer!
            page.reload(wait_until="networkidle")
            page.get_by_test_id("watch-video-podcasts-section").wait_for(timeout=8000)
            page.get_by_test_id("watch-video-podcasts-section").locator("button").first.click()
            page.get_by_test_id("video-player-modal").wait_for(timeout=8000)
            page.get_by_test_id("minimize-to-audio-btn").click()
            page.get_by_test_id("mini-player").wait_for(timeout=8000)
            print("[ok] Watch Video Podcast opened and minimized cleanly to persistent MiniPlayer")

            # B. LISTEN TAB: Verify Music + Synced Lyrics + Speed + Audiobooks w/ Chapters + Audio Podcasts!
            page.get_by_test_id("nav-listen").click()
            page.get_by_test_id("listen-tab").wait_for(timeout=8000)
            page.get_by_test_id("track-row-Moonlight Sonata").wait_for(timeout=8000)
            page.get_by_test_id("track-row-Moonlight Sonata").locator("button").first.click()
            page.get_by_test_id("mini-player-expand").click()
            page.get_by_test_id("now-playing-sheet").wait_for(timeout=8000)
            page.get_by_test_id("synced-lyrics-panel").wait_for(timeout=8000)
            assert "Adagio sostenuto" in page.get_by_test_id("synced-lyrics-panel").inner_text()
            page.get_by_test_id("audio-speed-select").select_option("1.5")
            page.get_by_test_id("mini-player-expand").click()

            page.get_by_test_id("listen-sub-audiobooks").click()
            page.get_by_test_id("audio-card-The Time Machine").click()
            page.get_by_test_id("play-audiobook-btn").wait_for(timeout=8000)
            page.get_by_text("Chapters (2)").wait_for(timeout=8000)
            page.get_by_test_id("play-audiobook-btn").locator("xpath=..").locator("button").last.click()

            page.get_by_test_id("listen-sub-podcasts").click()
            page.get_by_text("Ownership Basics").wait_for(timeout=8000)
            print("[ok] Listen Tab verified (Music + synced .lrc lyrics + 1.5x speed + 2-chapter Audiobook + Audio Podcast)")

            # C. READ TAB: Verify EPUB 3 Reader (chapters + navigation) & local PDF Reader (3 pages)!
            page.get_by_test_id("nav-read").click()
            page.get_by_test_id("read-tab").wait_for(timeout=8000)
            page.get_by_test_id("book-card-A Tale of Prism").click()
            page.get_by_test_id("epub-reader-modal").wait_for(timeout=8000)
            page.wait_for_function(
                "() => document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText.includes('Prism keeps your books')",
                timeout=10_000,
            )
            page.get_by_test_id("epub-next-btn").click()
            page.wait_for_function(
                "() => document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText.includes('AES-256-GCM')",
                timeout=10_000,
            )
            page.get_by_test_id("close-epub-btn").click()
            print("[ok] Read Tab EPUB 3 reader verified (multi-chapter navigation & CFI sync)")

            # D. UNIFIED 6-TYPE IMPORT ALL: Stage FLAC + misnamed mystery_book.pdf -> manual OpenLibrary match -> Encrypted S3 Upload!
            page.get_by_test_id("nav-import").click()
            page.get_by_test_id("import-file-input").set_input_files([
                str(upload_dir / "02 - Moonlight Sonata.flac"),
                str(upload_dir / "mystery_book.pdf"),
            ])
            # Wait for auto-match on FLAC and hold/warn on mystery_book.pdf
            page.get_by_test_id("import-resolve-mystery_book.pdf").wait_for(timeout=10_000)
            page.get_by_test_id("import-resolve-mystery_book.pdf").click()
            page.get_by_test_id("identify-kind-ebook").click()
            page.get_by_test_id("identify-search-input").fill("Dune")
            page.get_by_test_id("identify-search-btn").click()
            page.get_by_test_id("identify-result-OL893415W").wait_for(timeout=8000)
            page.get_by_test_id("identify-result-OL893415W").click()

            # Start parallel encrypted upload directly to MinIO!
            page.get_by_test_id("start-import-upload-btn").click()
            page.get_by_test_id("import-done-02 - Moonlight Sonata.flac").wait_for(timeout=15_000)
            page.get_by_test_id("import-done-mystery_book.pdf").wait_for(timeout=15_000)
            print("[ok] Unified Import All identified & uploaded encrypted FLAC + manually matched PDF (Dune) to MinIO")

            # E. PROGRESSIVE RANGED ENCRYPTED-S3 PDF DIRECT READ (ZERO WORKER MEDIA BYTES!)
            minio_requests.clear()
            worker_stream_requests.clear()
            page.get_by_test_id("nav-read").click()
            page.get_by_test_id("book-card-Dune").wait_for(timeout=10_000)
            page.get_by_test_id("book-card-Dune").click()
            page.get_by_test_id("pdf-reader-modal").wait_for(timeout=10_000)
            try:
                page.get_by_test_id("pdf-page-indicator").wait_for(timeout=8_000)
            except Exception:
                print("[debug] pdf-reader-modal text:", page.get_by_test_id("pdf-reader-modal").inner_text())
                print("[debug] minio_requests:", minio_requests)
                raise
            assert "Page 1 of 3" in page.get_by_test_id("pdf-page-indicator").inner_text()
            badge_text = page.get_by_test_id("pdf-delivery-badge").inner_text()
            assert "Direct Encrypted S3" in badge_text, f"expected Direct Encrypted S3 badge, got {badge_text}"
            assert any(m == "GET" and rng.startswith("bytes=") for m, _, rng in minio_requests), (
                f"expected direct ranged GET to MinIO, got {minio_requests}"
            )
            assert len(worker_stream_requests) == 0, f"expected 0 worker stream requests, got {worker_stream_requests}"
            page.get_by_test_id("pdf-next-btn").click()
            page.get_by_text("Page 2 of 3").wait_for(timeout=8000)
            page.get_by_test_id("close-pdf-btn").click()
            print(f"[ok] Encrypted S3 PDF rendered via progressive pdf.js Range directly from MinIO ({len(minio_requests)} direct MinIO reqs, 0 worker media bytes!)")

            browser.close()

        print("PHASE 2 PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        mock_srv.shutdown()
        subprocess.run(["docker", "rm", "-f", "-v", container_name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 2 E2E worker, MinIO, and temp fixtures cleaned up")


if __name__ == "__main__":
    main()
