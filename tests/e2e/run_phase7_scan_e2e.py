"""Disconnect the first two locations during a library scan, then reconnect and play."""

import os
import subprocess
import sys
import urllib.request

sys.dont_write_bytecode = True

from playwright.sync_api import expect

from run_phase6_web_e2e import S3_BUCKET, WORKER_BIN, audio, go, listen_item, sign_in, sigv4, start_minio, wait_until
from run_phase7_audio_e2e import run_media_test
from run_phase7_web_e2e import capture

SOURCES = "/api/v1/admin/sources"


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


def scan(ctx, first, host):
    api = ctx["api"]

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
        "name": "Archive", "endpoint_url": f"http://{host}", "region": "us-east-1", "bucket": S3_BUCKET,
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
    play(api, track(api, "Arrival"), uploaded, "s3_direct")
    assert (inbox / "Inbound.mp3").read_bytes() == added
    assert api("GET", "/api/v1/admin/library-stats")[0]["file_count"] == 3
    drive.rename(detached)
    assert cli("--source", "Films").returncode != 0
    expect(row).to_contain_text(after[disk]["last_error"])
    detached.rename(drive)
    assert cli("--source", "Films").returncode == 0
    expect(row).not_to_contain_text(after[disk]["last_error"])
    browser.close()
    print("[ok] disconnected disk and bucket, healthy folder scanned, touch recovery, three byte-exact tracks")


def exercise(ctx, first):
    container, port = start_minio(ctx["worker_log"].parent)
    try:
        host = f"127.0.0.1:{port}"
        wait_until(lambda: sigv4(host, "PUT", f"/{S3_BUCKET}") == 200, 60, "MinIO bucket")
        scan(ctx, first, host)
    finally:
        subprocess.run(["docker", "rm", "-f", "-v", container], check=True, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    run_media_test(lambda media: song(media, "Outbound", 390), lambda api: track(api, "Outbound"), exercise)
