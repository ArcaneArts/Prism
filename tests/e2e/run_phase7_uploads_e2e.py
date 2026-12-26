"""Uploads the phone apps finish on their own: the native engines against a real worker and MinIO,
and the Import page handing files over, closing and finding them again."""

import base64
import json
import os
import random
import shutil
import subprocess
import sys
import urllib.request

sys.dont_write_bytecode = True

from android_live import run_android_live
from run_phase5_web_e2e import start_import
from run_phase6_web_e2e import go, sign_in, wait_until
from run_phase7_import_e2e import catalog, local_library
from run_phase7_relay_e2e import ROOT, encrypted_library, fixture, prepare, run_media_test, run_remote

MIB = 1 << 20


def files(folder):
    """An odd size, one that ends with a sealed chunk, and an empty file."""
    folder.mkdir()
    noise = random.Random(7)
    sizes = {"Long.mkv": 11 * MIB + 12_345, "Even.mkv": 4 * 65_536, "Empty.txt": 0}
    for name, size in sizes.items():
        (folder / name).write_bytes(noise.randbytes(size))
    return [folder / name for name in sizes]


def plain_library(api):
    connection, = api("GET", "/api/v1/admin/storage-connections")
    source = api("POST", "/api/v1/admin/sources", {
        "name": "Plain uploads", "driver_kind": "s3", "storage_connection_id": connection["id"],
        "encrypt_s3": False, "s3_filename_mode": "plaintext", "root_path_or_prefix": "plain",
        "access_mode": "read_write", "watch_enabled": False,
    })
    return api("POST", "/api/v1/admin/libraries", {
        "name": "Plain imports", "content_type": "mixed", "default_upload_source_id": source["id"],
        "sources": [{"source_id": source["id"], "priority": 0, "include_globs": [], "exclude_globs": [],
                     "allow_uploads": True}],
    })["id"]


def reserve(api, library, path, prefix):
    target, = [entry for entry in api("GET", "/api/v1/uploads/targets") if entry["library_id"] == library]
    local = target["driver_kind"] == "local_fs"
    session = api("POST", "/api/v1/uploads", {
        "target_library_id": library, "target_source_id": target["source_id"], "relative_path": f"{prefix}-{path.name}",
        "plaintext_size_bytes": path.stat().st_size, "chunk_size_bytes": MIB if local else None, "conflict_policy": "rename",
    })
    assert session["direct_s3_multipart"] != local and bool(session["encryption"]) == target["encrypt_s3"]
    sealing = session["encryption"]
    return {
        "uploadId": session["upload_id"], "name": path.name, "path": str(path), "size": path.stat().st_size,
        "partBytes": session["chunk_size_bytes"], "directS3": session["direct_s3_multipart"],
        "sealing": sealing and {"key": sealing["file_key_b64"], "salt": sealing["file_salt_b64"],
                                "chunkSize": sealing["chunk_size_bytes"]},
    }


def swift(root, env):
    subprocess.run(["swift", "test", "--package-path", str(ROOT / "packages/mobile-native/ios/PrismNativeCore"),
                    "--scratch-path", str(root / "swift"), "--filter", "UploadLiveTests"],
                   env=env, check=True, timeout=900)


def android(root, env):
    run_android_live(root, env, "UploadOutboxTest.sendsFilesInPiecesAcrossRestarts")


def exercise(ctx, _movie):
    api, root = ctx["api"], ctx["worker_log"].parent
    libraries = [encrypted_library(api), plain_library(api)] if ctx["s3_host"] else [local_library(api, root / "Inbox")]
    originals = files(root / "originals")
    phones = {"android": android} | ({"ios": swift} if sys.platform == "darwin" else {})
    for name, send in phones.items():
        phone = root / name
        phone.mkdir()
        companion = api("POST", "/api/v1/auth/companion", {
            "device_id": f"car-{name}", "device_name": "Background uploads", "platform": name,
        })
        plan = phone / "uploads.json"
        plan.write_text(json.dumps({
            "worker": ctx["base"], "token": companion["access_token"],
            "uploads": [reserve(api, library, path, name) for library in libraries for path in originals],
        }))
        send(phone, {**os.environ, "PRISM_LIVE_UPLOADS": str(plan), "PRISM_LIVE_DIR": str(phone / "outbox")})
        assert not list((phone / "outbox").glob("*.bin")) and not list((phone / "outbox").glob("*.part"))
        for library in libraries:
            stored = catalog(api, library)
            for path in originals:
                row = stored[f"{name}-{path.name}"]
                status, _, data = api("GET", f"/api/v1/stream/{row.file}", raw=True)
                assert status == 200 and data == path.read_bytes(), (name, path.name, status, len(data))
        shutil.rmtree(phone)
        print(f"[ok] {name}: {len(originals)} files reached {len(libraries)} libraries byte for byte, closed after every part")


# The page's half of the app: it hands files over and hears what became of them.
APP = """(() => {
    const listeners = new Set();
    window.appChanged = upload => listeners.forEach(listener => listener(upload));
    window.__PRISM_PLATFORM__ = {
        runtime: "web", getSecret: async () => null, setSecret: async () => {}, deleteSecret: async () => {},
        uploads: {
            async send(owner, file, upload) {
                const bytes = new Uint8Array(await file.arrayBuffer());
                let text = "";
                for (let at = 0; at < bytes.length; at += 8192) text += String.fromCharCode(...bytes.subarray(at, at + 8192));
                await appTakes(btoa(text), upload);
            },
            // The test adds its half after the sign-in.
            list: async () => window.appHolds ? appHolds() : [],
            watch(listener) { listeners.add(listener); return () => listeners.delete(listener); },
            retry: id => appRetries(id),
            remove: id => appForgets(id),
        },
    };
})()"""


class App:
    """Keeps files like the native outbox and sends them with a session of its own."""

    def __init__(self, api):
        self.base, self.page = api.base, None
        self.token = api("POST", "/api/v1/auth/companion", {
            "device_id": "car-page", "device_name": "Background uploads", "platform": "ios"})["access_token"]
        self.files, self.held = {}, {}

    def open(self, ctx):
        browser, page, _ = sign_in(ctx, "phone", init_script=APP)
        requests = []
        page.on("request", lambda request: requests.append(request.url)
                if "/api/v1/uploads/" in request.url and request.method != "GET" else None)
        page.expose_function("appTakes", self.take)
        page.expose_function("appHolds", lambda: list(self.held.values()))
        page.expose_function("appRetries", lambda id: self.held[id].update(refusal=None))
        page.expose_function("appForgets", lambda id: self.held.pop(id, None) and None)
        self.page = page
        page.reload(wait_until="networkidle")
        return browser, page, requests

    def take(self, data, upload):
        id = upload["uploadId"]
        self.files[id] = (base64.b64decode(data), upload["partBytes"])
        size = len(self.files[id][0])
        self.held[id] = {"uploadId": id, "name": upload["name"], "sizeBytes": size, "sentBytes": 0, "totalBytes": size,
                         "finished": False, "refusal": None, "waiting": False}

    def change(self, id, **change):
        self.held[id] |= change
        if self.page:
            self.page.evaluate("upload => appChanged(upload)", self.held[id])

    def call(self, method, path, body, headers):
        request = urllib.request.Request(f"{self.base}/api/v1/uploads/{path}", body, headers | {
            "Authorization": f"Bearer {self.token}"}, method=method)
        with urllib.request.urlopen(request, timeout=60) as response:
            return response.headers

    def send(self, id, parts=None):
        data, size = self.files[id]
        sent = self.held[id]["sentBytes"]
        while sent < len(data) and parts != 0:
            headers = self.call("PATCH", id, data[sent:sent + size], {
                "Upload-Offset": str(sent), "Content-Type": "application/octet-stream"})
            sent = int(headers["Upload-Offset"])
            self.change(id, sentBytes=sent)
            parts = parts and parts - 1
        if sent == len(data):
            self.call("POST", f"{id}/complete", b'{"parts": [], "expected_blake3": null}', {"Content-Type": "application/json"})
            self.change(id, finished=True)


def closed_page(ctx, _movie):
    api, root = ctx["api"], ctx["worker_log"].parent
    library = local_library(api, root / "Inbox")
    folder = root / "camera"
    folder.mkdir()
    clips = [folder / "Harbour.mkv", folder / "Market.mkv"]
    for index, clip in enumerate(clips):
        clip.write_bytes(random.Random(index).randbytes(20 * MIB + index))
    app = App(api)
    browser, page, requests = app.open(ctx)
    start_import(page, clips, library)
    wait_until(lambda: page.wait_for_timeout(100) or len(app.held) == 2, 30, "both files to be handed over", interval_s=0)
    first, second = sorted(app.held, key=lambda id: app.held[id]["name"])
    app.send(first, parts=1)
    row = page.get_by_test_id(f"import-row-{clips[0].name}")
    shown = 5 + round(85 * app.held[first]["sentBytes"] / app.held[first]["totalBytes"])
    row.get_by_text(f"Uploading {shown}%").wait_for(timeout=5000)
    app.page = None
    browser.close()

    # The app goes on without the page.
    app.send(first)
    app.change(second, refusal="The destination is full. Free some space, then retry.")
    browser, page, later = app.open(ctx)
    go(page, "settings", "import")
    page.get_by_test_id(f"import-done-{clips[0].name}").wait_for(timeout=15_000)
    row = page.get_by_test_id(f"import-row-{clips[1].name}")
    row.get_by_role("alert").get_by_text("The destination is full").wait_for()
    row.get_by_role("button", name="Retry").click()
    wait_until(lambda: page.wait_for_timeout(50) or not app.held[second]["refusal"], 10, "the retry to reach the app", interval_s=0)
    app.send(second)
    page.get_by_test_id(f"import-done-{clips[1].name}").wait_for(timeout=15_000)
    wait_until(lambda: page.wait_for_timeout(50) or not app.held, 10, "the app to forget finished files", interval_s=0)
    assert not requests and not later, "the page sent something itself"
    stored = catalog(api, library)
    for clip in clips:
        status, _, data = api("GET", f"/api/v1/stream/{stored[clip.name].file}", raw=True)
        assert status == 200 and data == clip.read_bytes(), clip.name
    browser.close()
    print("[ok] Two files handed over, the page closed. One finished, one was refused and went on after Retry")


if __name__ == "__main__":
    for webkit in (False, True):
        run_media_test(fixture, prepare, closed_page, webkit=webkit)
    run_media_test(fixture, prepare, exercise)
    run_remote(exercise, fixture=fixture, link_ttl=None)
