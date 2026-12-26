"""Kill a worker holding a decrypted probe and verify recovery with the same identity."""

import os
import shutil
import signal
import sys
import tempfile
from pathlib import Path

from playwright.sync_api import sync_playwright

from run_phase6_web_e2e import S3_BUCKET, Api, sign_in, sigv4, start_worker, stop_worker, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import add_library, prepare
from run_phase7_relay_e2e import encrypted_library, import_files


def exercise(root, pg_port, minio_port):
    data = root / "worker"
    scratch = data / "tmp" / "analysis"
    original = movie(root / "original", duration=4, size="320x180")
    source = original.read_bytes()
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRISM_")}
    env["DATABASE_URL"] = f"postgres://prism:prismpass@127.0.0.1:{pg_port}/analysis"
    for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                    "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
        env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"
    host = f"127.0.0.1:{minio_port}"
    assert sigv4(host, "PUT", f"/{S3_BUCKET}") == 200

    # Keep the copy open at a deterministic point after decryption. The
    # helper exits when its parent dies, even if an assertion fails.
    probe = root / "ffprobe"
    held = root / "held"
    probe.write_text(f"""#!{sys.executable}
import os, sys, time
from pathlib import Path
parent = os.getppid()
path = Path(sys.argv[-1])
if path.is_relative_to({str(scratch)!r}):
    with path.open("rb"):
        Path({str(held)!r}).write_text(str(path))
        until = time.monotonic() + 120
        while os.getppid() == parent and time.monotonic() < until:
            time.sleep(0.02)
    sys.exit(1)
binary = {shutil.which('ffprobe')!r}
os.execv(binary, [binary, *sys.argv[1:]])
""")
    probe.chmod(0o700)
    worker, log, base = start_worker({**env, "PATH": f"{root}{os.pathsep}{env['PATH']}"}, data, root / "start.log")
    try:
        api = Api(base)
        add_library(api, root / "empty", host)
        encrypted_library(api)
        with sync_playwright() as pw:
            browser = pw.chromium.launch(headless=True, args=["--disable-audio-output"])
            ctx = {"api": api, "base": base, "browser": browser, "page_errors": []}
            _, page, _ = sign_in(ctx, "analysis")
            import_files(page, [original])
            browser.close()
            assert not ctx["page_errors"], ctx["page_errors"]
        copy = wait_until(lambda: held.exists() and held.read_text(), 60, "probe to open decrypted film")
        copy = Path(copy)
        assert copy.read_bytes() == source and copy.stat().st_mode & 0o077 == 0
        assert scratch.stat().st_mode & 0o077 == 0
        worker.kill()
        assert worker.wait(timeout=60) == -signal.SIGKILL
    finally:
        stop_worker(worker, log)

    assert copy.read_bytes() == source
    print(f"[crash] {len(source)} plaintext bytes left by interrupted analysis")
    unrelated = scratch / "prism-analysis-legacy.mp4"
    unrelated.write_bytes(b"unowned")
    link = scratch / "prism-analysis-link.mp4"
    link.symlink_to(original)
    worker, log, base = start_worker(env, data, root / "restart.log")
    try:
        api = Api(base, api.token)
        assert not copy.exists(), "decrypted probe survived restart"
        item = prepare(api)
        file, = api("GET", f"/api/v1/items/{item}")["files"]
        assert file["is_encrypted_s3"]
        status, _, recovered = api("GET", f"/api/v1/stream/{file['id']}", raw=True)
        assert status == 200 and recovered == source
    finally:
        stop_worker(worker, log)
    assert worker.returncode == 0 and set(scratch.iterdir()) == {unrelated, link}
    assert unrelated.read_bytes() == b"unowned" and link.is_symlink() and original.read_bytes() == source
    print("[ok] Removed the abandoned copy, resumed probing both tracks and read identical encrypted-source media")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="prism-analysis-", dir=os.environ["PRISM_TEST_DATA_DIR"]) as tmp:
        exercise(Path(tmp), int(sys.argv[1]), int(sys.argv[2]))
