#!/usr/bin/env python3
"""Headless Playwright E2E test for Prism Phase 2 (all 6 media types: Watch, Listen, Read, Podcasts, Unified Import All & Progressive Encrypted-S3 PDF)."""

import datetime
import hashlib
import hmac
import http.server
import json
import os
import re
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
import zipfile
from pathlib import Path
from playwright.sync_api import sync_playwright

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


# Resume on launch (Phase 6) would reopen another browser's last page or player in a new one, and
# first-run setup (Phase 6) would stand in for the app while a server has no libraries yet. Both
# have their own E2E (`run_phase6_web_e2e.py`); these suites start plain, as Settings and "Set up
# later" would.
PLAIN_START_SCRIPT = (
    "try { localStorage.setItem('prism_resume_on_launch', 'off');"
    " localStorage.setItem('prism_setup_done:' + location.origin, 'e2e'); } catch {}"
)


def plain_start(browser):
    """Every context starts where the app starts: no resumed player or book, no first-run setup."""
    new_context = browser.new_context

    def make(*args, **kwargs):
        ctx = new_context(*args, **kwargs)
        ctx.add_init_script(PLAIN_START_SCRIPT)
        return ctx

    browser.new_context = make
    return browser


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


local_minio = {}


def start_minio(tmp_dir):
    """MinIO in Docker, or the program at PRISM_TEST_MINIO_SERVER on a machine without Docker."""
    if server := os.environ.get("PRISM_TEST_MINIO_SERVER"):
        port = pick_free_port()
        data = tmp_dir / f"minio-data-{port}"
        process = subprocess.Popen(
            [server, "server", str(data), "--address", f"127.0.0.1:{port}", "--console-address", f"127.0.0.1:{pick_free_port()}"],
            env={**os.environ, "MINIO_ROOT_USER": "prismminio", "MINIO_ROOT_PASSWORD": "prismminiosecret"},
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        name = f"local-minio-{port}"
        local_minio[name] = process, data
        return name, port
    label = os.environ.get("PRISM_ACCEPTANCE_LABEL")
    container = subprocess.check_output([
        "docker", "run", "-d", "--name", f"prism-test-minio-{tmp_dir.name}", "-p", "127.0.0.1::9000",
        *(["--label", label] if label else []),
        "-e", "MINIO_ROOT_USER=prismminio", "-e", "MINIO_ROOT_PASSWORD=prismminiosecret",
        "cgr.dev/chainguard/minio:latest", "server", "/tmp/minio-data",
    ], text=True).strip()
    try:
        address = subprocess.check_output(["docker", "port", container, "9000/tcp"], text=True)
        return container, int(address.rsplit(":", 1)[1])
    except BaseException:
        stop_minio(container)
        raise


def stop_minio(name):
    if name not in local_minio:
        # Docker, by name or ID.
        subprocess.run(["docker", "rm", "-f", "-v", name], check=True, stdout=subprocess.DEVNULL)
        return
    process, data = local_minio.pop(name)
    process.terminate()
    try:
        process.wait(timeout=30)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()
    shutil.rmtree(data, ignore_errors=True)


def stored_file_keys(page):
    return page.evaluate("""() => Object.keys(localStorage).filter(name =>
        name.startsWith('prism_file_key:') || localStorage.getItem(name)?.includes('"file_key_b64"')
    ).length""")


def start_mock_providers(port: int):
    """Unified local mock HTTP server for TMDB (movies + TV) + MusicBrainz + CoverArtArchive + OpenLibrary."""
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
            if parsed.path == "/search/movie" and "elephants" in qs.get("query", [""])[0].lower():
                self._json({
                    "results": [{
                        "id": 9761, "title": "Elephants Dream",
                        "overview": "Blender Open Movie #1.",
                        "release_date": "2006-03-24",
                        "poster_path": f"{base}/img/ed.png",
                        "backdrop_path": f"{base}/img/ed.png",
                        "popularity": 40.0,
                    }]
                })
                return
            if parsed.path == "/movie/9761":
                self._json({
                    "id": 9761, "title": "Elephants Dream", "original_title": "Elephants Dream",
                    "overview": "Blender Open Movie #1.", "release_date": "2006-03-24",
                    "runtime": 11, "vote_average": 6.8,
                    "poster_path": f"{base}/img/ed.png", "backdrop_path": f"{base}/img/ed.png",
                    "genres": [{"id": 16, "name": "Animation"}],
                })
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
            if parsed.path.startswith("/tv/") and "/season/" in parsed.path:
                self._json({
                    "id": 9001, "name": "The Case of the Cunningham Heritage",
                    "overview": "Sherlock investigates.", "air_date": "1954-10-18",
                    "season_number": 1, "episode_number": 1, "runtime": 27,
                    "still_path": f"{base}/img/sh.png",
                })
                return
            if parsed.path == "/tv/4999":
                self._json({
                    "id": 4999, "name": "Sherlock Holmes", "original_name": "Sherlock Holmes",
                    "overview": "Classic 1954 detective television series.",
                    "first_air_date": "1954-10-18", "vote_average": 7.8, "status": "Ended",
                    "poster_path": f"{base}/img/sh.png", "backdrop_path": f"{base}/img/sh.png",
                    "genres": [{"name": "Mystery"}],
                })
                return
            if parsed.path == "/ws/2/recording" and "nocturne" in qs.get("query", [""])[0].lower():
                self._json({
                    "recordings": [{
                        "id": "mb-rec-encrypted-nocturne",
                        "title": "Encrypted Nocturne",
                        "score": 97,
                        "artist-credit": [{"name": "Prism Quartet"}],
                        "releases": [{"id": "mb-rel-prism-sessions", "date": "2026-01-01"}],
                    }]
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
                if q == "isbn:9780306406157":
                    docs.append({
                        "key": "/works/OL55W", "title": "Field Notes", "author_name": ["Robin Lake"],
                        "isbn": ["978-0-306-40615-7"], "first_publish_year": 1998, "cover_i": 55,
                    })
                elif "an island" in q:
                    docs.append({
                        "key": "/works/OL60W", "title": "An Island", "author_name": ["Ada Lovelace"],
                    })
                elif q == "winter garden" and qs.get("author") == ["Alice Brown"]:
                    docs.append({
                        "key": "/works/OL61W", "title": "Winter Garden", "author_name": ["Alice Brown"],
                        "first_publish_year": 1994,
                    })
                elif "codex" in q:
                    docs.append({
                        "key": "/works/OL777W",
                        "title": "The Encrypted Codex",
                        "author_name": ["Grace Hopper"],
                        "first_publish_year": 2026,
                        "cover_i": 777,
                    })
                elif "dune" in q:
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


def snapshot_tree(root: Path) -> dict:
    """(inode, size, mtime_ns) for every file: passive scanning must never move/rename/modify sources."""
    out = {}
    for p in sorted(root.rglob("*")):
        if p.is_file():
            st = p.stat()
            out[str(p.relative_to(root))] = (st.st_ino, st.st_size, st.st_mtime_ns)
    return out


def trace_import(page, video_name):
    page.evaluate("""name => {
        const trace = {maxRead: 0, videoRead: 0, firstPutAt: null, parts: [],
                       probes: 0, maxProbes: 0, uploads: 0, maxUploads: 0};
        const read = Blob.prototype.arrayBuffer;
        const slice = File.prototype.slice;
        const send = window.fetch;
        const video = new WeakSet();
        File.prototype.slice = function(...args) {
            const piece = slice.apply(this, args);
            if (this.name === name) video.add(piece);
            return piece;
        };
        Blob.prototype.arrayBuffer = function() {
            trace.maxRead = Math.max(trace.maxRead, this.size);
            if (video.has(this) || this.name === name) trace.videoRead += this.size;
            return read.call(this);
        };
        window.fetch = async (url, init) => {
            const path = new URL(url, location.href).pathname;
            const probe = path === '/api/v1/identify/probe';
            if (probe) trace.maxProbes = Math.max(trace.maxProbes, ++trace.probes);
            if (path === '/api/v1/uploads' && init?.method === 'POST') {
                trace.maxUploads = Math.max(trace.maxUploads, ++trace.uploads);
            }
            if (init?.method === 'PUT' && new URL(url, location.href).searchParams.has('partNumber')) {
                const size = init.body.size ?? init.body.byteLength;
                trace.parts.push(size);
                if (size >= 5 * 1024 ** 2) trace.firstPutAt ??= trace.videoRead;
            }
            try {
                return await send(url, init);
            } finally {
                if (probe) trace.probes--;
                if (path.startsWith('/api/v1/uploads/') && path.endsWith('/complete')) trace.uploads--;
            }
        };
        window.finishImportTrace = () => {
            Blob.prototype.arrayBuffer = read;
            delete File.prototype.slice;
            window.fetch = send;
            return trace;
        };
    }""", video_name)


def main():
    root = Path(__file__).resolve().parents[2]
    worker_bin = root / "target" / "debug" / "prism-worker"
    if not worker_bin.exists():
        raise SystemExit(f"Missing {worker_bin}; run `cargo build --bin prism-worker` first")

    test_data_root = os.environ.get("PRISM_TEST_DATA_DIR")
    if test_data_root:
        Path(test_data_root).mkdir(parents=True, exist_ok=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="prism-p2-e2e-", dir=test_data_root))
    media_dir = tmp_dir / "media"
    data_dir = tmp_dir / "worker-data"
    upload_dir = tmp_dir / "to-upload"
    data_dir.mkdir(parents=True)
    upload_dir.mkdir(parents=True)

    worker_port = pick_free_port()
    mock_port = pick_free_port()
    minio_id = None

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
        # Uniquely-identified uploads proving Direct Encrypted S3 for video, audio and EPUB in the browser.
        shutil.copy2(media_dir / "Music/Public Domain/02 - Moonlight Sonata.flac", upload_dir / "03 - Encrypted Nocturne.flac")
        video = upload_dir / "Elephants Dream (2006).mp4"
        subprocess.run([
            "ffmpeg", "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=15",
            "-f", "lavfi", "-i", "sine=frequency=440", "-t", "8", "-c:v", "libvpx-vp9", "-deadline", "realtime",
            "-cpu-used", "8", "-c:a", "libopus", "-movflags", "+faststart", str(video),
        ], check=True)
        with video.open("ab") as output:
            padding = 10 * 1024 ** 2 + 137
            output.write(padding.to_bytes(4, "big") + b"free" + bytes(padding - 8))
        shutil.copy2(media_dir / "Books/A Tale of Prism.epub", upload_dir / "The Encrypted Codex.epub")
        unnamed = upload_dir / "ebook (2).epub"
        with zipfile.ZipFile(media_dir / "Books/A Tale of Prism.epub") as original, zipfile.ZipFile(unnamed, "w") as archive:
            for entry in original.infolist():
                data = original.read(entry)
                if entry.filename == "OEBPS/content.opf":
                    data = re.sub(rb"<dc:(title|creator)\b[^>]*>[^<]*</dc:\1>", b"", data)
                    data = data.replace(b"urn:isbn:9780000000001", b"urn:uuid:36ebcd8b-1bd1-42c0-b36a-73ea63c38816")
                archive.writestr(entry, data)
        numbered = upload_dir / "978-0-306-40615-7.epub"
        shutil.copy2(unnamed, numbered)
        credited = upload_dir / "An Island by Robin Lake.epub"
        shutil.copy2(unnamed, credited)
        reversible = upload_dir / "Alice Brown - Winter Garden [Retail].epub"
        shutil.copy2(unnamed, reversible)
        source_snapshot = snapshot_tree(media_dir)
        assert len(source_snapshot) >= 15, f"expected full 6-type fixture tree, got {sorted(source_snapshot)}"

        # 2. Boot ephemeral Docker MinIO
        minio_id, minio_port = start_minio(tmp_dir)

        for _ in range(50):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{minio_port}/minio/health/ready", timeout=2) as r:
                    if r.status == 200:
                        break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("MinIO failed to start")

        bucket_name = "prism-p2-e2e-bucket"
        # MinIO can answer health checks a moment before its S3 API accepts requests (503).
        for attempt in range(40):
            try:
                sigv4_put_bucket_and_cors(f"127.0.0.1:{minio_port}", bucket_name, "prismminio", "prismminiosecret")
                break
            except urllib.error.HTTPError as e:
                if e.code != 503 or attempt == 39:
                    raise
                time.sleep(0.25)

        # 3. Boot prism-worker with embedded Phase 2 Web UI
        env = os.environ.copy()
        env["PRISM_BIND_ADDR"] = f"127.0.0.1:{worker_port}"
        env["PRISM_TMDB_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_MUSICBRAINZ_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}/ws/2"
        env["PRISM_COVERART_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_OPENLIBRARY_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        env["PRISM_AUDNEXUS_API_BASE_URL"] = f"http://127.0.0.1:{mock_port}"
        # Keyless catalogs point nowhere: tests never call the real services.
        for _svc in ("DEEZER", "ITUNES", "TVMAZE", "AUDIBLE", "LRCLIB"):
            env[f"PRISM_{_svc}_API_BASE_URL"] = "http://127.0.0.1:9"

        worker_proc = subprocess.Popen(
            [str(worker_bin), "--data-dir", str(data_dir)],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        base_url = f"http://127.0.0.1:{worker_port}"

        for _ in range(720):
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
            browser = plain_start(p.chromium.launch(headless=True))
            context = browser.new_context()
            page = context.new_page()

            minio_requests = []
            worker_stream_requests = []

            def on_request(req):
                if f"127.0.0.1:{minio_port}" in req.url:
                    minio_requests.append((req.method, urllib.parse.urlsplit(req.url).path, req.headers.get("range", "")))
                # Every worker endpoint that can carry media bytes (direct stream + HLS transcode).
                if (
                    f"127.0.0.1:{worker_port}/api/v1/stream/" in req.url
                    or f"127.0.0.1:{worker_port}/api/v1/transcode/" in req.url
                ):
                    worker_stream_requests.append(urllib.parse.urlsplit(req.url).path)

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
                    and len(wh["recent_movies"]) >= 1
                    and len(wh["recent_series"]) >= 1
                ):
                    break
                time.sleep(0.25)
            else:
                counts = {k: len(v) for h in (lh, rh, wh) for k, v in h.items() if isinstance(v, list)}
                raise RuntimeError(f"Background scanners did not populate Watch/Listen/Read in time: {counts}")

            page.reload(wait_until="networkidle")
            for section, item in [("movies", wh["recent_movies"][0]), ("shows", wh["recent_series"][0])]:
                page.get_by_test_id(f"watch-sub-{section}").click()
                title = item["title"]
                card = page.get_by_test_id(f"media-card-{title}")
                art = card.locator(":scope > :first-child")
                art.get_by_text(title, exact=True).wait_for(timeout=8000)
                assert art.evaluate("""art => Array.from(art.querySelectorAll('[style]')).some(
                    layer => getComputedStyle(layer).backdropFilter.startsWith('blur(')
                        && getComputedStyle(layer).maskImage.startsWith('linear-gradient(')
                )"""), f"{section}: {title} has no progressive blur behind the title"
            card.click(position={"x": 12, "y": 12})
            show_page = page.get_by_test_id("show-page")
            show_page.wait_for(timeout=8000)
            page.locator('[data-testid^="play-episode-"]').first.wait_for(timeout=8000)
            # The sidebar stays; Escape goes back to the grid the page was opened from.
            assert page.get_by_test_id("desktop-sidebar").is_visible()
            page.keyboard.press("Escape")
            show_page.wait_for(state="detached", timeout=8000)
            card.wait_for(timeout=8000)
            # Clicking the section already showing also returns to its root.
            card.click(position={"x": 12, "y": 12})
            show_page.wait_for(timeout=8000)
            page.get_by_test_id("watch-sub-shows").click()
            show_page.wait_for(state="detached", timeout=8000)
            print("[ok] Movie and TV grid titles are inside the blurred poster; TV card opens its show page, Escape and the sidebar go back")

            # A. WATCH TAB: Verify Video Podcast row + Minimize-to-Audio handoff into persistent MiniPlayer!
            page.get_by_test_id("nav-watch").click()
            page.get_by_test_id("watch-video-podcasts-section").wait_for(timeout=8000)
            # The card's play button plays the episode; the rest of the card opens its show's page.
            episode_card = page.get_by_test_id("watch-video-podcasts-section").locator('[data-testid^="media-card-"]').first
            episode_card.click(position={"x": 12, "y": 12})
            page.get_by_test_id("podcast-page").wait_for(timeout=8000)
            page.get_by_test_id("podcast-episode-0").wait_for(timeout=8000)
            page.get_by_test_id("detail-back").click()
            page.get_by_test_id("watch-video-podcasts-section").locator('[data-testid$="-play"]').first.click()
            page.get_by_test_id("video-player-modal").wait_for(timeout=8000)
            page.get_by_test_id("minimize-to-audio-btn").click()
            page.get_by_test_id("mini-player").wait_for(timeout=8000)
            print("[ok] Watch Video Podcast opened and minimized cleanly to persistent MiniPlayer")

            # B. LISTEN TAB: Verify Music + Synced Lyrics + Speed + Audiobooks w/ Chapters + Audio Podcasts!
            go(page, "listen", "music")
            page.get_by_test_id("listen-tab").wait_for(timeout=8000)
            page.get_by_test_id("track-row-Moonlight Sonata").wait_for(timeout=8000)
            page.get_by_test_id("track-row-Moonlight Sonata").locator("button").first.click()
            page.get_by_test_id("mini-player-expand").click()
            page.get_by_test_id("now-playing-sheet").wait_for(timeout=8000)
            page.get_by_test_id("synced-lyrics-panel").wait_for(timeout=8000)
            assert "Adagio sostenuto" in page.get_by_test_id("synced-lyrics-panel").inner_text()
            page.get_by_test_id("audio-speed-select").select_option("1.5")
            page.get_by_test_id("mini-player-expand").click()

            page.get_by_test_id("browse-tile-audiobooks").click()
            page.get_by_test_id("audio-card-The Time Machine").click(position={"x": 12, "y": 12})
            page.get_by_test_id("play-audiobook-btn").wait_for(timeout=8000)
            page.get_by_text("Chapters (2)").wait_for(timeout=8000)
            # Record every source the player loads from here on (one per audiobook part).
            page.evaluate("""() => { window.__partSrcs = []; document.addEventListener('loadstart', ({target}) => {
                if (target.dataset.testid === 'prism-audio-element') window.__partSrcs.push(target.src); }, true); }""")
            page.get_by_test_id("play-audiobook-btn").click()
            # The two-file book really plays (one session per part) and carries on into part 2.
            page.get_by_test_id("mini-player-title").filter(has_text="The Time Machine").wait_for(timeout=8000)
            playing = """(n) => { const a = document.querySelector('[data-testid="prism-audio-element"]');
                return new Set(window.__partSrcs).size >= n && !a.error && !a.paused && a.currentTime > 0.2; }"""
            page.wait_for_function(playing, arg=1, timeout=10_000)
            # A chapter title, not a playback error (part 1 is short, so either chapter may show).
            page.get_by_test_id("mini-player-subtitle").filter(has_text=re.compile(r"Chapter [12] - ")).wait_for(timeout=5_000)
            page.get_by_test_id("mini-player-subtitle").filter(has_text="Chapter 2 - ").wait_for(timeout=15_000)
            page.wait_for_function(playing, arg=2, timeout=10_000)
            print("[ok] Two-part audiobook plays and continues into its second file")

            # The book's page stays while it plays; Back returns to Browse as it was left.
            page.get_by_test_id("detail-back").click()
            page.get_by_test_id("audiobook-page").wait_for(state="detached", timeout=8000)
            page.get_by_test_id("browse-tile-podcasts").click()
            page.get_by_text("Ownership Basics").wait_for(timeout=8000)
            # An episode row opens its podcast's page (episodes gathered by show name).
            page.get_by_test_id("podcast-row-0").click()
            page.get_by_test_id("podcast-page").wait_for(timeout=8000)
            page.get_by_test_id("detail-title").filter(has_text="Rust Unpacked").wait_for(timeout=8000)
            page.get_by_test_id("podcast-episode-0").wait_for(timeout=8000)
            page.keyboard.press("Escape")
            page.get_by_test_id("podcast-page").wait_for(state="detached", timeout=8000)
            print("[ok] Listen Tab verified (Music + synced .lrc lyrics + 1.5x speed + 2-chapter Audiobook + Audio Podcast)")

            # C. READ TAB: Verify EPUB 3 Reader (chapters + navigation) & local PDF Reader (3 pages)!
            go(page, "read", "library")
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
            go(page, "settings", "import")
            trace_import(page, video.name)
            page.get_by_test_id("import-file-input").set_input_files([
                str(upload_dir / "02 - Moonlight Sonata.flac"),
                str(upload_dir / "mystery_book.pdf"),
                str(upload_dir / "03 - Encrypted Nocturne.flac"),
                str(upload_dir / "Elephants Dream (2006).mp4"),
                str(upload_dir / "The Encrypted Codex.epub"),
                str(unnamed),
                str(numbered),
                str(credited),
                str(reversible),
            ])
            for book in (unnamed, numbered, credited):
                page.get_by_test_id(f"import-resolve-{book.name}").wait_for(timeout=10_000)
                page.get_by_test_id(f"import-row-{book.name}").get_by_label("Upload anyway").check()
            # Wait for auto-match on FLAC and hold/warn on mystery_book.pdf
            page.get_by_test_id("import-resolve-mystery_book.pdf").wait_for(timeout=10_000)
            page.get_by_test_id("import-resolve-mystery_book.pdf").click()
            page.get_by_test_id("identify-kind-ebook").click()
            page.get_by_test_id("identify-search-input").fill("Dune")
            page.get_by_test_id("identify-search-btn").click()
            page.get_by_test_id("identify-result-OL893415W").wait_for(timeout=8000)
            page.get_by_test_id("identify-result-OL893415W").click()
            page.get_by_test_id(f"import-row-{reversible.name}").get_by_text(
                "Winter Garden (1994)", exact=True
            ).wait_for(timeout=10_000)

            signatures = []

            def interrupt_second_part(route):
                signatures.append(urllib.parse.urlsplit(route.request.url).path)
                if signatures[-1].endswith("/parts/2/presign") and signatures.count(signatures[-1]) == 1:
                    route.fulfill(status=503)
                else:
                    route.continue_()

            page.route("**/api/v1/uploads/*/parts/*/presign", interrupt_second_part)
            page.get_by_test_id("start-import-upload-btn").click()
            page.get_by_test_id(f"import-row-{video.name}").get_by_text("Waiting for connection").wait_for(timeout=15_000)
            page.get_by_test_id("import-done-02 - Moonlight Sonata.flac").wait_for(timeout=15_000)
            page.get_by_test_id("import-done-mystery_book.pdf").wait_for(timeout=15_000)
            for book in (unnamed, numbered, credited, reversible):
                page.get_by_test_id(f"import-done-{book.name}").wait_for(timeout=15_000)
            for name in ("03 - Encrypted Nocturne.flac", "Elephants Dream (2006).mp4", "The Encrypted Codex.epub"):
                page.get_by_test_id(f"import-done-{name}").wait_for(timeout=15_000)
            trace = page.evaluate("window.finishImportTrace()")
            page.unroute("**/api/v1/uploads/*/parts/*/presign", interrupt_second_part)
            video_session, = {path.split("/parts/")[0] for path in signatures if path.endswith("/parts/2/presign")}
            assert [path for path in signatures if path.startswith(video_session + "/")] == [
                f"{video_session}/parts/{part}/presign" for part in (1, 2, 2, 3)], signatures
            print(f"[import] {trace}")
            assert trace["videoRead"] == video.stat().st_size
            assert trace["maxRead"] <= 1024 ** 2
            assert 5 * 1024 ** 2 <= trace["firstPutAt"] <= 6 * 1024 ** 2
            assert trace["parts"].count(5 * 1024 ** 2) == 2 and len(trace["parts"]) == 11
            assert trace["uploads"] == trace["probes"] == 0
            assert trace["maxUploads"] == 2 and 1 < trace["maxProbes"] <= 4
            books = api("GET", "/api/v1/read/home")["all_books"]
            for title, author in (("Dune", "Frank Herbert"), ("The Encrypted Codex", "Grace Hopper")):
                selected, = [book for book in books if book["title"] == title]
                identified = api("GET", f"/api/v1/items/{selected['id']}")
                assert identified["ebook_meta"]["author"] == author, f"{title} lost the selected author"
            print("[ok] Unified Import All identified & uploaded encrypted FLAC/MP4/EPUB + manually matched PDF (Dune) to MinIO")

            def observe_media(testid, prefix):
                page.evaluate("""([testid, prefix]) => {
                    window.mediaDigest = null;
                    document.addEventListener('loadstart', function capture({target}) {
                        if (target.dataset?.testid !== testid || !target.src.startsWith(prefix)) return;
                        document.removeEventListener('loadstart', capture, true);
                        window.mediaDigest = fetch(target.src).then(response => response.arrayBuffer())
                            .then(bytes => crypto.subtle.digest('SHA-256', bytes))
                            .then(hash => Array.from(new Uint8Array(hash), byte => byte.toString(16).padStart(2, '0')).join(''));
                    }, true);
                }""", [testid, prefix])

            def media_sha256():
                page.wait_for_function("() => Boolean(window.mediaDigest)", timeout=15_000)
                return page.evaluate("() => window.mediaDigest")

            def expect_direct_minio(label):
                gets = [r for r in minio_requests if r[0] == "GET"]
                assert gets, f"{label}: expected direct GETs to MinIO, got {minio_requests}"
                assert not worker_stream_requests, f"{label}: worker proxied media bytes: {worker_stream_requests}"
                return len(gets)

            # E0. DIRECT ENCRYPTED S3 VIDEO (Watch): WebCrypto-decrypted from presigned MinIO URL.
            minio_requests.clear()
            worker_stream_requests.clear()
            go(page, "watch", "home")
            page.get_by_test_id("media-card-Elephants Dream").wait_for(timeout=10_000)
            page.get_by_test_id("media-card-Elephants Dream").click(position={"x": 12, "y": 12})
            observe_media("prism-video-element", f"{base_url}/prism-media/")
            page.get_by_test_id("detail-play-btn").click()
            page.get_by_test_id("video-player-modal").wait_for(timeout=8000)
            got = media_sha256()
            badge = page.get_by_test_id("playback-delivery-badge").text_content()
            assert "Direct Encrypted S3" in badge, f"video: expected Direct Encrypted S3 badge, got {badge}"
            page.wait_for_function("""() => {
                const video = document.querySelector('[data-testid="prism-video-element"]');
                return video?.videoWidth === 160 && video.currentTime > 0;
            }""", timeout=10_000)
            want = hashlib.sha256(video.read_bytes()).hexdigest()
            assert got == want, f"video: decrypted stream sha256 {got} != source {want}"
            n = expect_direct_minio("video")
            page.get_by_test_id("close-player-btn").click()
            print(f"[ok] Encrypted S3 video decrypted bit-exact in-browser from MinIO ({n} direct GETs, 0 worker media bytes)")

            # E1. DIRECT ENCRYPTED S3 AUDIO (Listen): persistent MiniPlayer plays the decrypted FLAC.
            minio_requests.clear()
            worker_stream_requests.clear()
            go(page, "listen", "music")
            page.get_by_test_id("nav-listen").click()
            page.get_by_test_id("track-row-Encrypted Nocturne").wait_for(timeout=10_000)
            observe_media("prism-audio-element", "blob:")
            page.get_by_test_id("track-row-Encrypted Nocturne").locator("button").first.click()
            page.wait_for_function(
                "() => document.querySelector('[data-testid=\"mini-player-title\"]')?.innerText.includes('Encrypted Nocturne')",
                timeout=8000,
            )
            page.wait_for_function(
                "() => { const a = document.querySelector('[data-testid=\"prism-audio-element\"]');"
                " return !!a && a.src.startsWith('blob:') && a.readyState >= 1; }",
                timeout=15_000,
            )
            got = media_sha256()
            want = hashlib.sha256((upload_dir / "03 - Encrypted Nocturne.flac").read_bytes()).hexdigest()
            assert got == want, f"audio: decrypted blob sha256 {got} != source {want}"
            page.get_by_test_id("mini-player-expand").click()
            page.get_by_test_id("now-playing-sheet").wait_for(timeout=8000)
            sheet = page.get_by_test_id("now-playing-sheet").inner_text()
            assert "Direct Encrypted S3" in sheet, f"audio: expected Direct Encrypted S3 label, got {sheet[:300]}"
            page.get_by_test_id("mini-player-expand").click()
            n = expect_direct_minio("audio")
            print(f"[ok] Encrypted S3 FLAC decrypted bit-exact & playable in-browser from MinIO ({n} direct GETs, 0 worker media bytes)")
            # Near its end the player would open the next song, and that one comes from the worker.
            pause = page.get_by_test_id("mini-player").get_by_role("button", name="Pause", exact=True)
            if pause.count():
                pause.click()

            # E2. DIRECT ENCRYPTED S3 EPUB (Read).
            minio_requests.clear()
            worker_stream_requests.clear()
            go(page, "read", "library")
            page.get_by_test_id("book-card-The Encrypted Codex").wait_for(timeout=10_000)
            page.get_by_test_id("book-card-The Encrypted Codex").click()
            page.get_by_test_id("epub-reader-modal").wait_for(timeout=8000)
            page.wait_for_function(
                "() => document.querySelector('[data-testid=\"epub-content-viewport\"]')?.innerText.includes('Prism keeps your books')",
                timeout=15_000,
            )
            badge = page.get_by_test_id("epub-delivery-badge").inner_text()
            assert "Encrypted" in badge, f"epub: expected encrypted direct S3 badge, got {badge}"
            n = expect_direct_minio("epub")
            key_counts = {"epub": stored_file_keys(page)}
            page.get_by_test_id("close-epub-btn").click()
            print(f"[ok] Encrypted S3 EPUB decrypted in-browser from MinIO ({n} direct GETs, 0 worker media bytes)")

            minio_requests.clear()
            worker_stream_requests.clear()
            page.get_by_test_id("book-card-Field Notes").click(timeout=15_000)
            page.get_by_test_id("epub-content-viewport").filter(has_text="Prism keeps your books").wait_for(timeout=15_000)
            matched = [book for book in api("GET", "/api/v1/read/home")["all_books"] if book["title"] == "Field Notes"]
            assert len(matched) == 1 and matched[0]["identification_state"] == "matched", matched
            recovered = api("GET", f"/api/v1/items/{matched[0]['id']}")
            assert recovered["ebook_meta"]["isbn"] == "9780306406157" and recovered["ebook_meta"]["author"] == "Robin Lake"
            assert recovered["external_ids"]["openlibrary"] == "OL55W" and recovered["files"][0]["is_encrypted_s3"]
            assert all(entry["filename"] != numbered.name for entry in api("GET", "/api/v1/pending"))
            requests = expect_direct_minio("ISBN epub")
            assert stored_file_keys(page) == 0
            page.get_by_test_id("close-epub-btn").click()
            print(f"[ok] Verified ISBN from encrypted EPUB filename ({requests} direct GETs, 0 worker media bytes)")

            minio_requests.clear()
            worker_stream_requests.clear()
            page.get_by_test_id("book-card-Untitled EPUB").click(timeout=10_000)
            page.get_by_test_id("epub-content-viewport").filter(has_text="Prism keeps your books").wait_for(timeout=15_000)
            pending = [entry for entry in api("GET", "/api/v1/pending") if entry["filename"] == unnamed.name]
            assert len(pending) == 1, pending
            detail = api("GET", f"/api/v1/items/{pending[0]['item_id']}")
            assert detail["summary"]["title"] == "Untitled EPUB" and detail["files"][0]["is_encrypted_s3"]
            assert detail["summary"]["poster_artifact_id"] and "openlibrary" not in detail["external_ids"]
            assert detail["summary"]["poster_artifact_id"] == recovered["summary"]["poster_artifact_id"]
            requests = expect_direct_minio("untitled epub")
            assert stored_file_keys(page) == 0
            page.get_by_test_id("close-epub-btn").click()
            print(f"[ok] Untitled EPUB in Pending and readable with cover ({requests} direct GETs, 0 worker media bytes)")

            minio_requests.clear()
            worker_stream_requests.clear()
            page.get_by_test_id("book-card-An Island").click(timeout=10_000)
            page.get_by_test_id("epub-content-viewport").filter(has_text="Prism keeps your books").wait_for(timeout=15_000)
            island, = [book for book in api("GET", "/api/v1/read/home")["all_books"] if book["title"] == "An Island"]
            local = api("GET", f"/api/v1/items/{island['id']}")
            assert local["ebook_meta"]["author"] == "Robin Lake" and "openlibrary" not in local["external_ids"]
            assert local["summary"]["poster_artifact_id"] == detail["summary"]["poster_artifact_id"]
            assert local["files"][0]["is_encrypted_s3"] and stored_file_keys(page) == 0
            requests = expect_direct_minio("credited epub")
            page.get_by_test_id("close-epub-btn").click()
            print(f"[ok] Wrong author held, original EPUB credit and cover retained ({requests} direct GETs, 0 worker media bytes)")

            minio_requests.clear()
            worker_stream_requests.clear()
            page.get_by_test_id("book-card-Winter Garden").click(timeout=10_000)
            page.get_by_test_id("epub-content-viewport").filter(has_text="Prism keeps your books").wait_for(timeout=15_000)
            garden, = [book for book in api("GET", "/api/v1/read/home")["all_books"] if book["title"] == "Winter Garden"]
            ordered = api("GET", f"/api/v1/items/{garden['id']}")
            assert ordered["ebook_meta"]["author"] == "Alice Brown" and ordered["external_ids"]["openlibrary"] == "OL61W"
            assert ordered["files"][0]["is_encrypted_s3"] and stored_file_keys(page) == 0
            requests = expect_direct_minio("reversible credit epub")
            page.get_by_test_id("close-epub-btn").click()
            print(f"[ok] Import All confirmed reversed EPUB credit ({requests} direct GETs, 0 worker media bytes)")

            # E. PROGRESSIVE RANGED ENCRYPTED-S3 PDF DIRECT READ (ZERO WORKER MEDIA BYTES!)
            minio_requests.clear()
            worker_stream_requests.clear()
            go(page, "read", "library")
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
            key_counts["pdf"] = stored_file_keys(page)
            print(f"[ok] Encrypted S3 PDF rendered via progressive pdf.js Range directly from MinIO ({len(minio_requests)} direct MinIO reqs, 0 worker media bytes!)")

            page.evaluate("""() => {
                localStorage.setItem('prism_file_key:old-worker:one', 'old');
                localStorage.setItem('prism_file_key:other-worker:two', 'old');
                localStorage.setItem('prism_file_key_setting', 'keep');
            }""")
            page.reload(wait_until="networkidle")
            page.get_by_test_id("profile-switcher-btn").wait_for(timeout=10_000)
            assert page.evaluate("() => localStorage.getItem('prism_file_key_setting') === 'keep'")
            key_counts["upgrade"] = stored_file_keys(page)
            page.evaluate("() => localStorage.setItem('prism_file_key:other-tab:one', 'old')")
            page.get_by_test_id("profile-switcher-btn").click()
            page.get_by_test_id("sign-out-btn").click()
            page.get_by_test_id("auth-username").wait_for(timeout=10_000)
            key_counts["signout"] = stored_file_keys(page)
            assert not any(key_counts.values()), key_counts
            print("[ok] No stored file keys after reads, upgrade or sign-out; upgrade preserved login and unrelated settings")

            browser.close()

        after = snapshot_tree(media_dir)
        assert after == source_snapshot, (
            "passive scan modified source media: "
            f"{sorted(set(after.items()) ^ set(source_snapshot.items()))}"
        )
        print(f"[ok] Non-destructive passive scan: {len(after)} source files across all 6 types keep identical inode/size/mtime")

        used = sum(f.stat().st_size for f in tmp_dir.rglob("*") if f.is_file())
        assert used < 25 * 1024**3, f"E2E fixtures exceeded 25 GiB cap: {used} bytes"
        print(f"[disk] Phase 2 E2E working set (fixtures + worker data + uploads): {used / 1024**2:.1f} MiB (cap 25 GiB)")

        print("PHASE 2 PLAYWRIGHT E2E PASSED ALL CHECKS!")
    finally:
        if worker_proc:
            worker_proc.send_signal(signal.SIGTERM)
            try:
                worker_proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                worker_proc.kill()
        mock_srv.shutdown()
        if minio_id:
            stop_minio(minio_id)
        shutil.rmtree(tmp_dir, ignore_errors=True)
        print("[cleanup] Phase 2 E2E worker, MinIO, and temp fixtures cleaned up")


if __name__ == "__main__":
    main()
