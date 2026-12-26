"""Close a real background Tauri window while another client streams from its worker."""

import os
import plistlib
import queue
import subprocess
import tempfile
import threading
import urllib.request
from contextlib import contextmanager
from pathlib import Path

from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, add_library, prepare
from run_phase7_native_hls_e2e import decode


DESKTOP = Path(__file__).resolve().parents[2] / "apps/desktop/src-tauri/target/debug/examples/tray_lifecycle"


@contextmanager
def desktop(root):
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRISM_") and k != "DATABASE_URL"}
    for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                    "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
        env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"
    env.update(HOME=str(root), CFFIXED_USER_HOME=str(root), PRISM_TEST_DATA_DIR=str(root),
               PRISM_DATA_DIR=str(root / "desktop"), PRISM_BIND_ADDR="127.0.0.1:0", RUST_LOG="warn")
    events = queue.Queue()
    with subprocess.Popen([DESKTOP, "--tray"], cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        def messages():
            for line in process.stdout:
                if line.startswith("[tray] "):
                    events.put(line[7:].strip())
            events.put("exited")

        def command(request, expected):
            if request:
                print(request, file=process.stdin, flush=True)
            reply = events.get(timeout=180)
            event, _, value = reply.partition(" ")
            assert event == expected, (event, expected)
            return value

        threading.Thread(target=messages, daemon=True).start()
        try:
            yield command(None, "ready"), command
        finally:
            if process.poll() is None:
                print("quit", file=process.stdin, flush=True)
                process.stdin.close()
                try:
                    process.wait(timeout=60)
                except subprocess.TimeoutExpired:
                    process.terminate()
                    try:
                        process.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()
                    raise
        assert process.returncode == 0, process.returncode
        assert not (root / "desktop/worker/pgdata/postmaster.pid").exists()
        assert not list((root / "desktop/worker/transcode").glob("*/.prism-hls"))


def play(api, item):
    job = api("POST", "/api/v1/playback/session", {
        "item_id": item, "audio_stream_index": 1,
        "capabilities": {"containers": ["mkv"], "audio_codecs": ["aac"], "video_codecs": ["h264"],
                         "supports_s3_direct_decrypt": False},
    })
    assert job["delivery"] == "worker_hls"
    decode(api.base + job["native_hls_url"], 440)
    return job


def exercise(root):
    (root / "Library").mkdir()
    agent = root / "Library/LaunchAgents/Prism Tray Test.plist"
    media = root / "media"
    source = movie(media, duration=16, gop=48, size="640x360")
    original = source.read_bytes()
    pid = root / "desktop/worker/pgdata/postmaster.pid"
    with desktop(root) as (url, command):
        api = Api(url)
        add_library(api, media)
        item = prepare(api)
        identity = api("GET", "/api/v1/info")["worker_id"]
        postgres = pid.read_text().splitlines()[0]
        print("[ok] --tray started hidden with the worker and managed PostgreSQL")
        command("enable", "enabled")
        settings = plistlib.loads(agent.read_bytes())
        assert settings["RunAtLoad"] is True
        assert settings["ProgramArguments"] == [str(DESKTOP.resolve()), "--tray"]
        command("open", "open")
        first = play(api, item)
        request = urllib.request.Request(f"{url}/api/v1/stream/{first['media_file_id']}", headers={
            "Authorization": f"Bearer {api.token}", "Range": "bytes=32768-",
        })
        with urllib.request.urlopen(request, timeout=60) as stream:
            assert stream.status == 206
            prefix = stream.read(65536)
            assert prefix == original[32768:98304]
            command("close", "hidden")
            assert stream.read() == original[98304:]
        decode(url + first["native_hls_url"], 440)
        assert pid.read_text().splitlines()[0] == postgres
        print(f"[ok] Close hid the window, kept {len(original) - 32768} range bytes intact and replayed 440 Hz")
        api.base = command("restart", "restarted")
        assert pid.read_text().splitlines()[0] != postgres
        assert api("GET", "/api/v1/info")["worker_id"] == identity
        assert api("GET", "/api/v1/auth/me")["username"] == "admin"
        assert api("GET", first["stream_url"], raw=True)[0] == 404
        second = play(api, item)
        assert first["session_id"] != second["session_id"]
        print("[ok] Restart retained identity and sign-in, rejected the old stream and played a fresh one")
        command("open", "open")
        command("close", "hidden")

    with desktop(root) as (url, command):
        command("disable", "disabled")
        assert not agent.exists()
        print("[ok] Start at Login persisted the --tray command in the temporary home and disabled it after relaunch")
        api = Api(url, api.token)
        assert api("GET", "/api/v1/info")["worker_id"] == identity
        assert api("GET", second["stream_url"], raw=True)[0] == 404
        assert prepare(api) == item
        play(api, item)
    assert source.read_bytes() == original
    print("[ok] Tray relaunch kept the catalog and original. Both quits removed HLS scratch and stopped PostgreSQL")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="tray-", dir=os.environ["PRISM_TEST_DATA_DIR"]) as scratch:
        exercise(Path(scratch))
