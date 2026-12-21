"""Disconnect the first two locations during a library scan, then reconnect and play."""

import os
import subprocess
import sys
import threading
import urllib.request
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import S3_BUCKET, WORKER_BIN, audio, go, listen_item, sign_in, sigv4, start_minio, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture

SOURCES = "/api/v1/admin/sources"


class BucketReads(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.server.deny_reads.is_set() and self.path.startswith(f"/{S3_BUCKET}/records/"):
            self.server.denied.append(self.path.split("?")[0])
            self.send_error(403, "Access denied")
            return
        upstream = HTTPConnection(self.server.minio, timeout=10)
        try:
            upstream.request("GET", self.path, headers=dict(self.headers))
            response = upstream.getresponse()
            body = response.read()
            self.send_response(response.status)
            for key, value in response.getheaders():
                if key.lower() not in ("connection", "transfer-encoding", "content-length"):
                    self.send_header(key, value)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        finally:
            upstream.close()


def song(folder, title, frequency):
    path = folder / f"{title}.mp3"
    audio(path, 2, frequency, tags={"title": title, "artist": "The Crew", "album": "Passage"})
    return path.read_bytes()


def track(api, title):
    return wait_until(lambda: listen_item(api, "track", title), 15, f"track {title}")["id"]


def play(api, item_id, original, delivery):
    session = api("POST", "/api/v1/playback/session", {
        "item_id": item_id, "capabilities": {"video_codecs": [], "audio_codecs": ["mp3"],
                                            "containers": ["mp3"], "supports_s3_direct_decrypt": False},
    })
    assert session["delivery"] == delivery
    if delivery == "s3_direct":
        with urllib.request.urlopen(session["stream_url"], timeout=10) as stream:
            data = stream.read()
    else:
        status, _, data = api("GET", session["stream_url"], raw=True)
        assert status == 200
    assert data == original
    return session["media_file_id"]


def scan(ctx, first, proxy):
    api = ctx["api"]
    host = proxy.minio

    def cli(*args):
        return subprocess.run([WORKER_BIN.with_name("prism"), "rescan", "--url", ctx["base"], *args],
                              env={"PATH": os.environ["PATH"], "PRISM_TOKEN": api.token}, text=True,
                              capture_output=True, timeout=30)

    root = ctx["worker_log"].parent
    drive, detached, inbox = root / "media", root / "disconnected", root / "inbox"
    inbox.mkdir()
    original = (drive / "Outbound.mp3").read_bytes()
    file_id = play(api, first, original, "worker_stream")
    connection = api("POST", "/api/v1/admin/storage-connections", {
        "name": "Archive", "endpoint_url": f"http://127.0.0.1:{proxy.server_port}", "region": "us-east-1",
        "bucket": S3_BUCKET, "presign_public_endpoint_url": f"http://{host}",
        "path_style": True, "access_key_id": "prismminio", "secret_access_key": "prismminiosecret",
    })
    disk = api("GET", SOURCES)[0]["id"]
    remote = api("POST", SOURCES, {
        "name": "Archive", "driver_kind": "s3", "storage_connection_id": connection["id"], "encrypt_s3": False,
        "root_path_or_prefix": "records", "access_mode": "read_only", "watch_enabled": False,
    })["id"]
    local = api("POST", SOURCES, {
        "name": "Inbox", "driver_kind": "local_fs", "root_path_or_prefix": str(inbox),
        "access_mode": "read_only", "watch_enabled": False,
    })["id"]
    library = f"/api/v1/admin/libraries/{ctx['library_id']}"
    api("PUT", library + "/sources", {"sources": [
        {"source_id": key, "priority": priority, "include_globs": [], "exclude_globs": [], "allow_uploads": False}
        for priority, key in enumerate([disk, remote, local])
    ]})

    def sources():
        return {row["id"]: row for row in api("GET", SOURCES)}

    wait_until(lambda: all(source["last_scanned_at"] for source in sources().values()), 15, "initial scans")
    browser, page, _ = sign_in(ctx, "scans", touch=True)
    go(page, "admin", "libraries")
    page.get_by_test_id("library-card-Movies").click()
    row = page.get_by_test_id("source-row-Films")
    bucket = page.get_by_test_id("source-row-Archive")
    expect(row).to_be_visible()
    expect(bucket).to_be_visible()
    before = sources()
    drive.rename(detached)
    assert sigv4(host, "DELETE", f"/{S3_BUCKET}") == 204
    added = song(inbox, "Inbound", 510)
    with page.expect_response(f"**{library}/scan") as response:
        page.get_by_test_id("library-scan").press("Enter")
    assert not response.value.ok
    after = sources()
    print("[scan]", response.value.status, [(entry["name"], entry["status"],
          entry["last_scanned_at"] != before[key]["last_scanned_at"]) for key, entry in after.items()])
    assert after[local]["last_scanned_at"] != before[local]["last_scanned_at"], "healthy folder was skipped"
    assert "1 of 3" in response.value.json()["message"]
    assert str(root) not in response.value.text() and host not in response.value.text()
    for key, location in [(disk, row), (remote, bucket)]:
        assert after[key]["status"] == "offline" and after[key]["last_error"]
        assert after[key]["last_scanned_at"] == before[key]["last_scanned_at"]
        assert str(root) not in after[key]["last_error"] and host not in after[key]["last_error"]
        expect(location).to_contain_text(after[key]["last_error"])
    second = track(api, "Inbound")
    second_file = play(api, second, added, "worker_stream")
    assert track(api, "Outbound") == first
    result = cli()
    assert result.returncode != 0 and "Scanned Inbox" in result.stdout and "1 of 3" in result.stderr
    assert "Films" in result.stderr and "Archive" in result.stderr
    assert str(root) not in result.stderr and host not in result.stderr and api.token not in result.stderr
    assert sources()[local]["last_scanned_at"] != after[local]["last_scanned_at"]
    page.get_by_test_id("library-reidentify-Movies").click()
    page.get_by_test_id("admin-reidentify-confirm").click()
    expect(page.get_by_text("Rescan incomplete. Scanned 1 of 3 storage locations.")).to_be_visible(timeout=15000)
    assert track(api, "Outbound") == first and track(api, "Inbound") == second
    expect(page.get_by_test_id("toast")).to_have_count(0, timeout=10000)
    page.set_viewport_size({"width": 390, "height": 844})
    storage = page.get_by_test_id("library-storage")
    storage.evaluate("section => section.scrollIntoView({block: 'center', behavior: 'instant'})")
    capture(page, storage, "storage-outage")
    with page.expect_response(f"**{SOURCES}/{local}/scan") as healthy:
        page.get_by_test_id("source-row-Inbox").get_by_role("button", name="Scan", exact=True).tap()
    assert healthy.value.ok and healthy.value.json()["newly_discovered"] == 0
    with page.expect_response(f"**{SOURCES}/{disk}/scan") as failed:
        row.get_by_role("button", name="Scan", exact=True).tap()
    assert not failed.value.ok and str(root) not in failed.value.text()
    detached.rename(drive)
    assert sigv4(host, "PUT", f"/{S3_BUCKET}") == 200
    uploaded = song(root, "Arrival", 630)
    assert sigv4(host, "PUT", f"/{S3_BUCKET}/records/Arrival.mp3", uploaded) == 200
    for key, location in [(disk, row), (remote, bucket)]:
        with page.expect_response(f"**{SOURCES}/{key}/scan") as recovered:
            location.get_by_role("button", name="Scan", exact=True).tap()
        assert recovered.value.ok and recovered.value.json()["total_objects"] == 1
        expect(location).not_to_contain_text(after[key]["last_error"])
    for source in sources().values():
        assert source["status"] == "online" and not source["last_error"]
    for _ in range(2):
        report = api("POST", library + "/scan")
        assert report["total_objects"] == 3 and report["newly_discovered"] == 0
    assert play(api, track(api, "Outbound"), original, "worker_stream") == file_id
    assert play(api, track(api, "Inbound"), added, "worker_stream") == second_file
    third = track(api, "Arrival")
    third_file = play(api, third, uploaded, "s3_direct")
    assert (inbox / "Inbound.mp3").read_bytes() == added
    assert api("GET", "/api/v1/admin/library-stats")[0]["file_count"] == 3
    drive.rename(detached)
    assert cli("--source", "Films").returncode != 0
    expect(row).to_contain_text(after[disk]["last_error"])
    detached.rename(drive)
    assert cli("--source", "Films").returncode == 0
    expect(row).not_to_contain_text(after[disk]["last_error"])
    proxy.deny_reads.set()
    last_listing = sources()[remote]["last_scanned_at"]
    page.get_by_test_id("library-reidentify-Movies").tap()
    with page.expect_response(f"**{library}/reidentify") as response:
        page.get_by_test_id("admin-reidentify-confirm").tap()
    job_id = response.value.json()["job_id"]

    def finished(key):
        return next((job for job in api("GET", "/api/v1/admin/jobs")
                     if job["id"] == key and job["state"] in ("succeeded", "failed")), None)

    failed = wait_until(lambda: finished(job_id), 15, "rescan after denied GET")
    assert sources()[remote]["last_scanned_at"] != last_listing and sources()[remote]["status"] == "online"
    assert f"/{S3_BUCKET}/records/Arrival.mp3" in proxy.denied
    print("[scan] denied GETs:", len(proxy.denied), "rescan:", failed["state"])
    assert failed["state"] == "failed" and failed["attempts"] == 1
    expect(page.get_by_text("Rescan incomplete. Couldn't read 1 of 3 files.", exact=False)).to_be_visible(timeout=5000)
    assert track(api, "Arrival") == third
    assert not any(entry["source_id"] == remote for entry in api("GET", "/api/v1/pending"))
    fresh = song(root, "Return", 770)
    assert sigv4(host, "PUT", f"/{S3_BUCKET}/records/04.mp3", fresh) == 200
    assert api("POST", f"{SOURCES}/{remote}/scan")["newly_discovered"] == 1
    retry = wait_until(lambda: next((job for job in api("GET", "/api/v1/admin/jobs")
                                     if job["job_type"] == "probe_object" and job["state"] == "queued"
                                     and job["attempts"] == 1), None), 15, "queued read retry")
    pending = next(entry for entry in api("GET", "/api/v1/pending") if entry["filename"] == "04.mp3")
    assert pending["processing_state"] == "failed" and pending["processing_error"]
    for error in (pending["processing_error"], retry["error_message"], failed["error_message"]):
        assert not any(secret in error for secret in (host, "127.0.0.1", "records/", "prismminio", api.token))
    proxy.deny_reads.clear()
    recovered = wait_until(lambda: finished(retry["id"]), 42, "automatic read retry")
    assert recovered["state"] == "succeeded" and recovered["attempts"] == 2 and not recovered["error_message"]
    assert track(api, "Return") == pending["item_id"]
    play(api, pending["item_id"], fresh, "s3_direct")
    page.get_by_test_id("library-reidentify-Movies").tap()
    page.get_by_test_id("admin-reidentify-confirm").tap()
    expect(page.get_by_text("Movies rescanned")).to_be_visible(timeout=15000)
    assert play(api, track(api, "Arrival"), uploaded, "s3_direct") == third_file
    assert api("GET", "/api/v1/admin/library-stats")[0]["file_count"] == 4
    browser.close()
    print("[ok] disk and bucket outages, denied GET, automatic retry, touch recovery, four byte-exact tracks")


def exercise(ctx, first):
    container, port = start_minio(ctx["worker_log"].parent)
    try:
        host = f"127.0.0.1:{port}"
        wait_until(lambda: sigv4(host, "PUT", f"/{S3_BUCKET}") == 200, 60, "MinIO bucket")
        with ThreadingHTTPServer(("127.0.0.1", 0), BucketReads) as proxy:
            proxy.minio = host
            proxy.deny_reads = threading.Event()
            proxy.denied = []
            thread = threading.Thread(target=proxy.serve_forever, daemon=True)
            thread.start()
            try:
                scan(ctx, first, proxy)
            finally:
                proxy.shutdown()
                thread.join()
    finally:
        subprocess.run(["docker", "rm", "-f", "-v", container], check=True, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    run_media_test(lambda media: song(media, "Outbound", 390), lambda api: track(api, "Outbound"), exercise)
