"""Import a mixed batch through a linked relay, including ambiguous successful writes."""

import hashlib
import subprocess
import sys
from dataclasses import dataclass
from urllib.parse import urlsplit

sys.dont_write_bytecode = True

from run_phase2_web_e2e import trace_import
from run_phase7_relay_e2e import (
    ROOT, VIDEO, encrypted_library, fixture, go, import_files, prepare, relay, run_media_test, run_remote,
    sign_in, stored_file_keys, wait_until,
)


CHUNK = 5 * 1024 * 1024
UPLOADS = "/api/v1/uploads"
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
        with page.expect_response(receiver.base + UPLOADS + "/targets", timeout=12000) as targets:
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

    pending = wait_until(ready, 20, "tagged podcast and TV episode awaiting review")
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
    section.get_by_text("Storage Engines", exact=True).first.wait_for(timeout=8000)
    section.locator('[data-testid$="-play"]').first.click()
    video = page.get_by_test_id(VIDEO)
    if ctx["s3_host"]:
        # A direct client without H.264 must authorize conversion explicitly.
        page.wait_for_function("""() => {
            const video = document.querySelector('[data-testid=prism-video-element]');
            return video?.error || video?.currentTime > 0.2;
        }""", timeout=10000)
        assert len(sessions) == 1 and sessions[0].json()["delivery"] == "s3_direct"
        if video.evaluate("v => !!v.error"):
            page.get_by_role("button", name="Play through worker").click(timeout=5000)
    page.wait_for_function("v => v.videoWidth === 320 && v.currentTime > 0.2 && !v.error",
                           arg=video.element_handle(), timeout=10000)
    assert video.evaluate("v => v.getVideoPlaybackQuality().totalVideoFrames > 0 && v.webkitAudioDecodedByteCount > 0")
    assert 1 <= len(sessions) <= 2
    if len(sessions) == 2:
        job = sessions[1].json()
        assert job["delivery"] == "worker_hls" and job["media_file_id"] == sessions[0].json()["media_file_id"]
    print("[ok] Watch delivery", [r.json()["delivery"] for r in sessions])
    page.get_by_test_id("close-player-btn").click()
    page.get_by_test_id("video-player-modal").wait_for(state="detached", timeout=8000)
    go(page, "listen", "music")
    page.get_by_test_id("browse-tile-podcasts").click()
    page.get_by_test_id("play-podcast-0").click(timeout=8000)
    page.wait_for_function("a => a.currentTime > 0.2 && !a.error",
                           arg=page.get_by_test_id("prism-audio-element").element_handle(), timeout=10000)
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


if __name__ == "__main__":
    run_media_test(fixture, prepare, exercise)
    run_remote(exercise, fixture=fixture, link_ttl=None)
