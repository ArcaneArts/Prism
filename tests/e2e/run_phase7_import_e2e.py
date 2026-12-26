"""Import a mixed batch through a linked relay, including ambiguous successful writes."""

import hashlib
import math
import random
import socket
import subprocess
import sys
import threading
import time
import uuid
from contextlib import suppress
from dataclasses import dataclass
from urllib.parse import parse_qs, urlsplit

sys.dont_write_bytecode = True

from run_phase2_web_e2e import trace_import
from run_phase5_web_e2e import start_import
from run_phase6_web_e2e import S3_BUCKET, webm
from run_phase7_web_e2e import capture
from run_phase7_relay_e2e import (
    ROOT, VIDEO, audio, encrypted_library, fixture, go, import_files, prepare, reading_files, relay,
    run_media_test, run_remote, sign_in, stored_file_keys, wait_until,
)


CHUNK = 5 * 1024 * 1024
UPLOADS = "/api/v1/uploads"
WAITING = "Waiting for connection"
KINDS = {
    "Big.Buck.Bunny.*.mp4": "movie",
    "Sherlock.*.mkv": "episode",
    "*.flac": "track",
    "*.m4b": "audiobook",
    "*Ownership Basics.mp3": "podcast_episode",
    "*Storage Engines.mp4": "podcast_episode",
    "*.epub": "ebook",
    "*.pdf": "ebook",
}


def batch(folder):
    subprocess.run(["bash", ROOT / "tests/fixtures/generate_fixtures.sh", folder], check=True)
    files = {}
    for pattern, kind in KINDS.items():
        path, = folder.rglob(pattern)
        if kind == "movie":
            with path.open("ab") as movie:
                movie.write((CHUNK + 8).to_bytes(4, "big") + b"free" + bytes(CHUNK))
        files[path] = kind
    return files


def local_library(api, folder):
    folder.mkdir()
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Inbox", "driver_kind": "local_fs", "root_path_or_prefix": str(folder),
        "access_mode": "read_write", "watch_enabled": False,
    })
    return api("POST", "/api/v1/admin/libraries", {
        "name": "Local imports", "content_type": "mixed", "default_upload_source_id": source["id"],
        "sources": [{"source_id": source["id"], "priority": 0, "include_globs": [], "exclude_globs": [],
                     "allow_uploads": True}],
    })["id"]


def through_relay(ctx, files):
    api = ctx["api"]
    encrypted = bool(ctx["s3_host"])
    starts, completed = [], []
    parts, presigns = [], []
    chunks, offsets = [], []
    with relay(api) as receiver:
        browser, page, _ = sign_in(ctx, "mixed-import")
        wait_until(lambda: receiver("GET", "/_relay/health")["linked_devices"] >= 2, 10, "relay linkage")
        trace_import(page, next(path.name for path in files if files[path] == "movie"))
        page.route(api.base + "/api/v1/**", lambda route: route.abort("connectionrefused"))

        def observe(request):
            address = urlsplit(request.url)
            if address.netloc == ctx["s3_host"] and request.method == "PUT":
                assert not {"authorization", "x-prism-relay-token"}.intersection(request.all_headers())
                parts.append(address.path)
            if request.url.startswith(receiver.base + UPLOADS):
                if request.method == "POST" and address.path == UPLOADS:
                    starts.append(request.post_data_json["relative_path"])
                if request.method == "GET" and address.path.endswith("/presign"):
                    presigns.append(address.path)

        def interrupt(route):
            request = route.request
            path = urlsplit(request.url).path
            if request.method == "PATCH":
                response = route.fetch()
                assert response.status == 204, response.status
                start = int(request.headers["upload-offset"])
                end = int(response.headers["upload-offset"])
                chunks.append((path, start, end - start))
                if end == CHUNK:
                    return route.abort("connectionreset")
                return route.fulfill(response=response)
            elif request.method == "HEAD":
                response = route.fetch()
                assert response.status == 204, response.status
                offsets.append((path, int(response.headers["upload-offset"])))
                return route.fulfill(response=response)
            elif request.method == "POST" and path.endswith("/complete"):
                response = route.fetch()
                assert response.status == 201, response.status
                result = response.json()
                assert path == f"{UPLOADS}/{result['upload_id']}/complete"
                completed.append((path, result["source_object_id"]))
                if encrypted and len(completed) == 1:
                    return route.abort("connectionreset")
                return route.fulfill(response=response)
            route.continue_()

        page.on("request", observe)
        page.route(receiver.base + UPLOADS + "/**", interrupt)
        with page.expect_response(receiver.base + UPLOADS + "/targets", timeout=30_000) as targets:
            import_files(page, files)
        assert targets.value.ok and stored_file_keys(page) == 0
        trace = page.evaluate("window.finishImportTrace()")
        browser.close()

    assert trace["probes"] == 0 and trace["maxProbes"] > 0 and trace["maxUploads"] > 1, trace
    assert sorted(starts) == sorted(path.name for path in files), starts
    assert len(set(completed)) == len(files) == len({obj for _, obj in completed}), completed
    total = sum(path.stat().st_size for path in files)
    if encrypted:
        assert not chunks and not offsets
        assert len(parts) == len(presigns) == len(set(presigns)) == len(files) + 1
        assert len(set(parts)) == len(files) and len(trace["parts"]) == len(parts)
        sent = sum(trace["parts"])
        assert sent > total
        assert len(completed) == len(files) + 1 and completed.count(completed[0]) == 2, completed
        print(f"[ok] {len(parts)} direct MinIO parts, {sent} encrypted bytes, one completion replay")
    else:
        assert not parts and not presigns and len(completed) == len(files)
        assert len(chunks) == len(files) + 1 and sum(size for _, _, size in chunks) == total, chunks
        (movie, offset), = offsets
        assert offset == CHUNK and [start for path, start, _ in chunks if path == movie] == [0, CHUNK], chunks
        print(f"[ok] {total} bytes via relay, HEAD confirmed {offset} bytes after lost PATCH reply")
    return {obj for _, obj in completed}


@dataclass(frozen=True)
class Imported:
    item: str
    kind: str
    tab: str
    file: str
    obj: str
    size: int
    encrypted: bool


def catalog(api, library):
    result = {}
    for item in api("GET", f"/api/v1/libraries/{library}/items"):
        detail = api("GET", f"/api/v1/items/{item['id']}")
        for file in detail["files"]:
            name = file["filename"]
            assert name not in result, name
            result[name] = Imported(item["id"], item["item_kind"], item["client_tab"], file["id"],
                                    file["source_object_id"], file["size_bytes"], file["is_encrypted_s3"])
    return result


def classified(api, library, files):
    # No TV provider is reachable. Confirm that the episode waits for review,
    # then file it by hand using the same endpoint as Fix match.
    episode, = (path.name for path, kind in files.items() if kind == "episode")

    expected = {path.name: kind for path, kind in files.items()}
    expected[episode] = "unclassified_video"

    def ready():
        result = catalog(api, library)
        actual = {name: row.kind for name, row in result.items()}
        assert actual == expected, actual
        item = result[episode].item
        assert api("GET", f"/api/v1/items/{item}")["summary"]["identification_state"] == "uncategorized"
        return item

    pending = wait_until(ready, 120, "tagged podcast and TV episode awaiting review")
    api("POST", f"/api/v1/items/{pending}/identify", {
        "provider": "manual", "external_id": "sherlock-holmes-1954", "item_kind": "episode",
        "title": "Sherlock Holmes", "year": 1954, "season_number": 1, "episode_number": 1,
    })
    result = catalog(api, library)
    assert result[episode].kind == "episode"
    return result


def play_podcasts(ctx):
    browser, page, _ = sign_in(ctx, "import-listener")
    sessions = []
    page.on("response", lambda res: sessions.append(res) if res.url.endswith("/playback/session") else None)
    section = page.get_by_test_id("watch-video-podcasts-section")
    section.get_by_text("Storage Engines", exact=True).first.wait_for(timeout=30_000)
    section.locator('[data-testid$="-play"]').first.click()
    video = page.get_by_test_id(VIDEO)
    if ctx["s3_host"]:
        # A direct client without H.264 must authorize conversion explicitly.
        page.wait_for_function("""() => {
            const video = document.querySelector('[data-testid=prism-video-element]');
            return video?.error || video?.currentTime > 0.2;
        }""", timeout=60_000)
        assert len(sessions) == 1 and sessions[0].json()["delivery"] == "s3_direct"
        if video.evaluate("v => !!v.error"):
            page.get_by_role("button", name="Play through worker").click(timeout=30_000)
    page.wait_for_function("v => v.videoWidth === 320 && v.currentTime > 0.2 && !v.error",
                           arg=video.element_handle(), timeout=60_000)
    assert video.evaluate("v => v.getVideoPlaybackQuality().totalVideoFrames > 0 && v.webkitAudioDecodedByteCount > 0")
    assert 1 <= len(sessions) <= 2
    if len(sessions) == 2:
        job = sessions[1].json()
        assert job["delivery"] == "worker_hls" and job["media_file_id"] == sessions[0].json()["media_file_id"]
    print("[ok] Watch delivery", [r.json()["delivery"] for r in sessions])
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=30_000)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-podcasts").click()
    page.get_by_test_id("play-podcast-0").click(timeout=30_000)
    page.wait_for_function("a => a.currentTime > 0.2 && !a.error",
                           arg=page.get_by_test_id("prism-audio-element").element_handle(), timeout=60_000)
    assert page.get_by_test_id("prism-audio-element").evaluate("a => a.webkitAudioDecodedByteCount > 0")
    browser.close()
    print("[ok] A second browser played the imported Watch and Listen podcast episodes")


def exercise(ctx, _movie):
    api, root = ctx["api"], ctx["worker_log"].parent
    encrypted = bool(ctx["s3_host"])
    library = encrypted_library(api) if encrypted else local_library(api, root / "Inbox")
    files = batch(root / "originals")

    def originals():
        return {path.name: (path.stat().st_ino, path.stat().st_mtime_ns, hashlib.sha256(path.read_bytes()).digest())
                for path in files}

    before = originals()
    objects = through_relay(ctx, files)
    result = classified(api, library, files)
    assert set(result) == set(before), list(result)
    assert {row.obj for row in result.values()} == objects
    for _ in range(2):
        scan = api("POST", f"/api/v1/admin/libraries/{library}/scan")
        assert (scan["total_objects"], scan["newly_discovered"]) == (len(files), 0), scan
        assert catalog(api, library) == result
    for path, expected in files.items():
        row = result[path.name]
        assert row.kind == expected and row.encrypted == encrypted and row.size == path.stat().st_size, row
        if row.kind == "podcast_episode":
            video = path.suffix == ".mp4"
            assert row.tab == ("watch" if video else "listen"), row
            detail = api("GET", f"/api/v1/items/{row.item}")
            metadata = detail["podcast_meta"]
            assert metadata["is_video"] == video and metadata["episode_number"] == 1, metadata
            assert metadata["show_name"] == ("Systems Live" if video else "Rust Unpacked"), metadata
        status, _, data = api("GET", f"/api/v1/stream/{row.file}", raw=True)
        assert status == 200 and hashlib.sha256(data).digest() == before[path.name][2], path.name
    play_podcasts(ctx)
    assert originals() == before
    print("[ok] Eight stable objects across two scans, correct media kinds, podcast tabs and plaintext hashes")


class Cable:
    """A TCP path to a service. Pulling it drops the open connections and refuses new ones."""

    def __init__(self, service):
        host, _, port = service.rpartition(":")
        self.service = (host, int(port))
        self.address = ("127.0.0.1", 0)
        self.lock = threading.Lock()
        self.sent, self.limit = 0, math.inf
        self.full = threading.Event()
        self.plug()

    @property
    def netloc(self):
        return "%s:%d" % self.address

    def plug(self):
        listener = socket.create_server(self.address)
        listener.settimeout(0.1)
        self.address = listener.getsockname()
        self.pulled = threading.Event()
        self.sockets = []
        self.acceptor = threading.Thread(target=self.accept, args=(listener, self.pulled), daemon=True)
        self.acceptor.start()

    def pull(self):
        self.pulled.set()
        self.acceptor.join()
        self.limit = math.inf
        for end in self.sockets:
            with suppress(OSError):
                end.shutdown(socket.SHUT_RDWR)
            end.close()

    def hold_after(self, size):
        """Stops forwarding once the browser sent `size` more bytes, so that the cable is pulled mid-transfer."""
        self.limit = self.sent + size

    def accept(self, listener, pulled):
        with listener:
            while not pulled.is_set():
                with suppress(TimeoutError):
                    client, _ = listener.accept()
                    server = socket.create_connection(self.service)
                    self.sockets += [client, server]
                    for source, sink in ((client, server), (server, client)):
                        threading.Thread(target=self.forward, args=(source, sink, source is client, pulled),
                                         daemon=True).start()

    def forward(self, source, sink, upload, pulled):
        with suppress(OSError):
            while data := source.recv(1 << 16):
                if upload:
                    with self.lock:
                        self.sent += len(data)
                    if self.sent >= self.limit:
                        self.full.set()
                        pulled.wait()
                        return
                sink.sendall(data)
            sink.shutdown(socket.SHUT_WR)


def watch_parts(page):
    """Logs each part or chunk as the page sends it and as the storage or worker confirms it."""
    log = []

    def part(request):
        address = urlsplit(request.url)
        if request.method == "PUT" and "partNumber" in address.query:
            return address.path, int(parse_qs(address.query)["partNumber"][0])
        if request.method == "PATCH" and address.path.startswith(UPLOADS):
            return address.path, int(request.headers["upload-offset"])

    def confirm(response):
        request = response.request
        if response.ok and part(request):
            log.append(("confirmed", *part(request)))
        if response.ok and request.method == "HEAD" and "upload-offset" in response.headers:
            path, offset = urlsplit(request.url).path, int(response.headers["upload-offset"])
            log.extend(("confirmed", path, start) for start in range(0, offset, CHUNK))

    page.on("request", lambda request: log.append(("sent", *part(request))) if part(request) else None)
    page.on("response", confirm)
    return log


def outage(ctx, _movie):
    """The network goes away for a minute in the middle of two batches. Nobody touches the pages."""
    api, root = ctx["api"], ctx["worker_log"].parent
    clip, = (root / "media").rglob("*.mp4")
    noise = random.Random(7)
    files = []
    for name, padding in (("Harbor 01.mp4", 12 * 1024 * 1024), ("Harbor 02.mp4", 13 * 1024 * 1024), ("Harbor 03.mp4", 64)):
        path = root / name
        path.write_bytes(clip.read_bytes() + (padding + 8).to_bytes(4, "big") + b"free" + noise.randbytes(padding))
        files.append(path)
    storage = Cable(ctx["s3_host"])
    connection = api("POST", "/api/v1/admin/storage-connections", {
        "name": "MinIO over a cable", "endpoint_url": f"http://{storage.netloc}", "presign_public_endpoint_url": None,
        "region": "us-east-1", "bucket": S3_BUCKET, "path_style": True,
        "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
    })
    libraries = {"encrypted": encrypted_library(api, connection), "local": local_library(api, root / "Inbox")}
    workers = {name: Cable(urlsplit(api.base).netloc) for name in libraries}
    cables = [storage, *workers.values()]
    tabs, logs, starts = {}, {}, []
    try:
        for name in libraries:
            browser, page, _ = sign_in({**ctx, "base": f"http://{workers[name].netloc}"}, f"outage-{name}")
            tabs[name] = browser, page
            logs[name] = watch_parts(page)
            page.on("response", lambda response: starts.append(response.request.post_data_json["relative_path"])
                    if response.request.method == "POST" and urlsplit(response.url).path == UPLOADS and response.ok else None)
        # Two files are on their way at once, so more than two parts means that at least one was stored.
        held = [storage, workers["local"]]
        for cable, (name, (_, page)) in zip(held, tabs.items()):
            cable.hold_after(2 * CHUNK + CHUNK // 2)
            start_import(page, files, libraries[name])

        def everywhere(check):
            for _, page in tabs.values():
                page.wait_for_timeout(20)
            return all(check(page) for _, page in tabs.values())

        def row(page, path):
            return page.get_by_test_id(f"import-row-{path.name}").inner_text()

        def halfway():
            return (everywhere(lambda page: "Queued" in row(page, files[2])) and all(cable.full.is_set() for cable in held)
                    and all(any(event == "confirmed" for event, *_ in log) for log in logs.values()))

        wait_until(halfway, 60, "both batches to be halfway", interval_s=0)
        for cable in cables:
            cable.pull()
        pulled = time.monotonic()
        wait_until(lambda: everywhere(lambda page: all(WAITING in row(page, f) for f in files[:2])),
                   60, "both rows of both pages to wait for the connection", interval_s=0)
        wait_until(lambda: everywhere(lambda _: time.monotonic() - pulled >= 60), 90, "a minute without a connection", interval_s=0)
        for _, page in tabs.values():
            section = page.get_by_test_id("import-all-tab")
            assert all(WAITING in row(page, f) for f in files[:2]), section.inner_text()
            assert "Queued" in row(page, files[2])
            assert not section.get_by_role("button", name="Retry").count(), section.inner_text()
        capture(tabs["encrypted"][1], tabs["encrypted"][1].get_by_test_id("import-all-tab"), "import-waiting")
        for cable in cables:
            cable.plug()
        plugged = time.monotonic()
        wait_until(lambda: everywhere(lambda page: all(page.get_by_test_id(f"import-done-{f.name}").count() for f in files)),
                   120, "both batches to finish by themselves", interval_s=0)
        print(f"[ok] Two batches finished {time.monotonic() - plugged:.1f}s after a {plugged - pulled:.0f}s outage")

        # The worker reads the encrypted files back over the same cable.
        assert sorted(starts) == sorted(path.name for path in files * 2), starts
        for name, log in logs.items():
            confirmed = set()
            for event, *part in log:
                assert event == "confirmed" or tuple(part) not in confirmed, (name, part, log)
                if event == "confirmed":
                    confirmed.add(tuple(part))
            repeated = sum(event == "sent" for event, *_ in log) - len({tuple(part) for event, *part in log if event == "sent"})
            assert confirmed and repeated > 0, (name, log)
            print(f"[ok] {name}: {len(confirmed)} parts confirmed once, {repeated} interrupted sends repeated")
        for name, library in libraries.items():
            saved = wait_until(lambda: (rows := catalog(api, library)) and len(rows) == len(files) and rows, 60, f"{name} files")
            assert set(saved) == {path.name for path in files} and len({row.obj for row in saved.values()}) == len(files), saved
            for path in files:
                status, _, data = api("GET", f"/api/v1/stream/{saved[path.name].file}", raw=True)
                assert status == 200, (name, path.name, status)
                assert hashlib.sha256(data).digest() == hashlib.sha256(path.read_bytes()).digest(), (name, path.name)
        assert not list((root / "Inbox" / ".prism-tmp").iterdir())
        print("[ok] Six files saved once with their original bytes")
    finally:
        for browser, _ in tabs.values():
            browser.close()
        for cable in cables:
            cable.pull()


OPEN_TIMEOUT = 30_000


def open_book(page, title):
    go(page, "read", "library")
    # A book that was opened before is also listed under Currently reading.
    page.get_by_test_id(f"book-card-{title}").last.click(timeout=OPEN_TIMEOUT)


def open_epub(page):
    open_book(page, "Sea Glass")
    page.get_by_test_id("epub-content-viewport").filter(has_text="The tide fell.").wait_for(timeout=OPEN_TIMEOUT)
    page.get_by_test_id("close-epub-btn").click()


def open_pdf(page):
    open_book(page, "Field Notes")
    page.get_by_text("Page 1 of 3").wait_for(timeout=OPEN_TIMEOUT)
    page.get_by_test_id("close-pdf-btn").click()


def open_cbz(page):
    open_book(page, "Vault Rangers #9: Cipher Night")
    page.wait_for_function("""() => {
        const image = document.querySelector('[data-testid="comic-page"]');
        return image?.complete && image.naturalWidth > 0;
    }""", timeout=OPEN_TIMEOUT)
    page.get_by_test_id("close-comic-btn").click()


def play_song(page):
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-songs").click()
    page.get_by_test_id("track-row-Foam").get_by_role("button", name="Play Foam").click()
    page.wait_for_function("""() => {
        const audio = document.querySelector('[data-testid="prism-audio-element"]');
        return audio?.currentTime > 0.2 && !audio.error && audio.webkitAudioDecodedByteCount > 0;
    }""", timeout=OPEN_TIMEOUT)
    page.get_by_test_id("mini-player").get_by_role("button", name="Stop", exact=True).click()


def play_video(page):
    go(page, "watch", "movies")
    page.get_by_test_id("media-card-Harbor Lights").first.click(position={"x": 20, "y": 20})
    page.get_by_test_id("detail-play-btn").click()
    page.wait_for_function("""() => {
        const video = document.querySelector('[data-testid="prism-video-element"]');
        return video?.videoWidth === 320 && video.currentTime > 0.2 && !video.error;
    }""", timeout=OPEN_TIMEOUT)
    page.get_by_test_id("close-player-btn").click()


SEALED = {"EPUB": open_epub, "PDF": open_pdf, "comic": open_cbz, "song": play_song, "video": play_video}


def open_each(ctx, page, label):
    """Opens one small encrypted file of each kind and returns how the worker delivered them."""
    sessions, deliveries, direct, streams = [], [], [], []

    def observe(response):
        address = urlsplit(response.url)
        if address.path.endswith("/playback/session") and response.request.method == "POST":
            sessions.append(response)
        elif address.netloc == ctx["s3_host"]:
            direct.append(response.status)
        elif address.path.startswith("/api/v1/stream/"):
            streams.append(response.status)

    page.on("response", observe)
    for opened in SEALED.values():
        opened(page)
        deliveries += [response.json()["delivery"] for response in sessions]
        sessions.clear()
    print(f"[ok] {label}: {deliveries}, {len(direct)} reads from MinIO, {len(streams)} from the worker")
    return deliveries, direct, streams


def plain_http(ctx, _movie):
    """Opens the app like http://nas:8420, where browsers have no WebCrypto, service workers or randomUUID."""
    api, root = ctx["api"], ctx["worker_log"].parent
    library = encrypted_library(api)
    local = local_library(api, root / "Inbox")
    folder = root / "sealed"
    reading_files(folder)
    audio(folder / "01 - Foam.mp3", 20, 510, tags={"title": "Foam", "artist": "Blue Shoal", "album": "Shorelines", "track": "1"})
    webm(folder / "Harbor Lights (2019).webm", 8, 440)
    files = [path for path in folder.rglob("*") if path.is_file()]
    assert len(files) == 5 and all(path.stat().st_size < 2 * 1024 * 1024 for path in files)
    browser, page, _ = sign_in(ctx, "secure")
    assert page.evaluate("isSecureContext")
    start_import(page, files, library)
    for path in files:
        page.get_by_test_id(f"import-done-{path.name}").wait_for(timeout=60_000)
    wait_until(lambda: len(rows := catalog(api, library)) == 5 and all(row.encrypted for row in rows.values()), 60, "five encrypted files")
    deliveries, direct, streams = open_each(ctx, page, "secure page")
    assert deliveries == ["s3_direct"] * 5 and direct and not streams, (deliveries, streams)
    browser.close()

    # Chromium trusts loopback addresses, not a name that leads to one.
    lan = ctx["browser"].browser_type.launch(headless=True, args=[
        "--disable-audio-output", "--host-resolver-rules=MAP nas.test 127.0.0.1",
    ])
    nas = {**ctx, "browser": lan, "base": f"http://nas.test:{urlsplit(api.base).port}"}
    try:
        browser, page, _ = sign_in(nas, "plain-http")
        assert page.evaluate("[isSecureContext, crypto.subtle, crypto.randomUUID, navigator.serviceWorker].every(value => !value)")
        deliveries, direct, streams = open_each(ctx, page, "plain http page")
        assert deliveries == ["worker_stream"] * 5 and streams and not direct, (deliveries, direct)

        uploads = []
        page.on("request", lambda request: uploads.append(request.post_data_json["target_library_id"])
                if request.method == "POST" and urlsplit(request.url).path == UPLOADS else None)
        extra = root / "Field Recording.mp4"
        extra.write_bytes(files[0].read_bytes())
        go(page, "settings", "import")
        section = page.get_by_test_id("import-all-tab")
        choice = page.get_by_test_id("import-library-select")
        choice.select_option(library)
        page.get_by_test_id("import-file-input").set_input_files(extra)
        page.get_by_test_id(f"import-row-{extra.name}").get_by_label("Upload anyway").check(timeout=30_000)
        section.get_by_role("alert").filter(has_text="HTTPS or the desktop app").wait_for()
        start = page.get_by_test_id("start-import-upload-btn")
        assert start.is_disabled() and not uploads
        capture(page, section, "import-needs-https")
        choice.select_option(local)
        assert not section.get_by_role("alert").count()
        start.click()
        page.get_by_test_id(f"import-done-{extra.name}").wait_for(timeout=60_000)
        assert uploads == [local] and (root / "Inbox" / extra.name).read_bytes() == extra.read_bytes()
        browser.close()
        print("[ok] Encrypted import explained what it needs and sent nothing. The folder import worked")

        key = "prism_offline_device_id"
        ids = []
        for label, script in [("first", None), ("second", None), ("shared", f"""
            if (!sessionStorage.seeded) {{ localStorage.setItem('{key}', 'this-device'); sessionStorage.seeded = 1; }}""")]:
            browser, page, _ = sign_in(nas, label, new_device=True, init_script=script)
            saved = []
            page.on("request", lambda request: saved.append(request.post_data_json["device_id"])
                    if request.method == "PUT" and request.url.endswith("/me/launch-state") else None)

            def move():
                # The app saves a change of place once it has restored where the account was last.
                go(page, "listen")
                go(page, "read")
                page.wait_for_timeout(500)
                return saved

            wait_until(move, 90, "the launch state to be saved", interval_s=0)
            ids.append(page.evaluate("key => localStorage.getItem(key)", key))
            assert set(saved) == {ids[-1]}, (saved, ids)
            page.reload()
            page.get_by_test_id("desktop-sidebar").wait_for(timeout=30_000)
            assert page.evaluate("key => localStorage.getItem(key)", key) == ids[-1]
            browser.close()
        assert len(set(ids)) == 3 and all(uuid.UUID(value).version == 4 for value in ids), ids
        print("[ok] Three browsers got ids of their own, one of them in place of this-device")
    finally:
        lan.close()


if __name__ == "__main__":
    run_media_test(fixture, prepare, exercise)
    run_remote(exercise, fixture=fixture, link_ttl=None)
    run_remote(outage, fixture=fixture, link_ttl=None)
    run_remote(plain_http, fixture=fixture, link_ttl=None)
