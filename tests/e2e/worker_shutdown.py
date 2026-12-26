"""Stop a worker in the middle of a video probe and its previews, then finish both after restart."""

import os
import shutil
import signal
import sys
import tempfile
import time
from pathlib import Path

from run_phase6_web_e2e import Api, start_worker, wait_until
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import add_library, prepare


def hold(folder, tool, marker):
    """A stand-in that hangs at the first matching command, as on a slow mount. Only a kill ends it in time."""
    folder.mkdir()
    held = folder / "held"
    wrapper = folder / tool
    wrapper.write_text(f"""#!{sys.executable}
import os, sys, time
from pathlib import Path
if {marker!r} in " ".join(sys.argv):
    Path({str(held)!r}).write_text(str(os.getpid()))
    time.sleep(600)
    sys.exit(1)
binary = {shutil.which(tool)!r}
os.execv(binary, [binary, *sys.argv[1:]])
""")
    wrapper.chmod(0o700)
    return held


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def exercise(root):
    media, data = root / "media", root / "worker"
    source = movie(media, duration=4, size="320x180")
    original = source.read_bytes()
    env = {k: v for k, v in os.environ.items() if k != "DATABASE_URL" and not k.startswith("PRISM_")}
    for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                    "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
        env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"
    # A busy host stops even an idle worker slowly. Whatever else it is doing may add at most five seconds.
    worker, log, _ = start_worker(env, data, root / "idle.log")
    began = time.monotonic()
    worker.send_signal(signal.SIGTERM)
    try:
        assert worker.wait(timeout=60) == 0, worker.returncode
    finally:
        if worker.poll() is None:
            worker.kill()
            worker.wait()
        log.close()
    idle = time.monotonic() - began
    token = None
    for tool, marker, stage in (("ffprobe", source.name, "probe"), ("ffmpeg", "tile=", "previews")):
        held = hold(root / stage, tool, marker)
        worker, log, base = start_worker({**env, "PATH": f"{held.parent}{os.pathsep}{env['PATH']}"},
                                         data, root / f"{stage}.log")
        try:
            api = Api(base, token)
            if token is None:
                add_library(api, media)
                token = api.token
            pid = int(wait_until(lambda: held.exists() and held.read_text(), 120, f"{stage} to start"))
            began = time.monotonic()
            worker.send_signal(signal.SIGTERM)
            assert worker.wait(timeout=60) == 0, worker.returncode
            took = time.monotonic() - began
        finally:
            if worker.poll() is None:
                worker.kill()
                worker.wait()
            log.close()
        assert took < idle + 5, f"shutdown waited {took:.1f}s for the {stage}, {idle:.1f}s when idle"
        try:
            wait_until(lambda: not alive(pid), 10, f"{stage} process to exit")
        finally:
            if alive(pid):
                os.kill(pid, signal.SIGKILL)
        print(f"[ok] Stopped in {took * 1000:.0f} ms during the {stage} and ended its {tool}")

    worker, log, base = start_worker(env, data, root / "restarted.log")
    try:
        api = Api(base, token)
        item = prepare(api)
        detail = wait_until(lambda: (d := api("GET", f"/api/v1/items/{item}")).get("trickplay_vtt_artifact_id") and d,
                            120, "previews after restart")
        assert len(detail["files"]) == 1 and len(detail["files"][0]["audio_streams"]) == 2, detail["files"]
        assert len(api("GET", "/api/v1/watch/home")["recent_movies"]) == 1
    finally:
        worker.send_signal(signal.SIGTERM)
        assert worker.wait(timeout=60) == 0, worker.returncode
        log.close()
    assert source.read_bytes() == original
    print("[ok] Restart finished the probe and previews once, with one film and its original file unchanged")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="prism-shutdown-", dir=os.environ["PRISM_TEST_DATA_DIR"]) as tmp:
        exercise(Path(tmp))
