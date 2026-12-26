"""Launch a relocated worker with media tools outside its inherited PATH."""

import hashlib
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

import run_phase6_web_e2e as server
from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, FILM, add_library, wait_until
from run_phase7_native_hls_e2e import decode
from run_phase7_remote_load_e2e import remux_request


def install(directory):
    directory.mkdir(parents=True, exist_ok=True)
    for tool in ("ffmpeg", "ffprobe"):
        wrapper = directory / tool
        # Record the operation only. Never record input paths, arguments or URLs.
        wrapper.write_text(f"""#!{sys.executable}
import os, sys
from pathlib import Path
binary = {shutil.which(tool)!r}
args = sys.argv[1:]
operation = next((name for name in ['-show_streams', '-show_chapters', '-encoders', 'hls', '-vf']
                  if name in args), 'other')
with Path(__file__).with_name('operations').open('a') as log:
    print({tool!r}, operation, file=log)
if '-encoders' in args and Path(__file__).with_name('reject-list').exists():
    sys.exit(1)
os.execv(binary, [binary, *args])
""")
        wrapper.chmod(0o700)


def exercise(root, media, mode):
    root.mkdir()
    directory = root / "Prism application"
    if mode == "bundle":
        directory = directory / "Prism.app" / "Contents" / "MacOS"
    directory.mkdir(parents=True)
    executable = directory / "prism-worker"
    shutil.copy2(server.WORKER_BIN, executable)
    packaged = directory / "prism-tools"
    if mode == "bundle":
        packaged = directory.parent / "Resources" / "prism-tools"
    if mode != "path":
        install(packaged)
    tools = packaged
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRISM_") and k != "DATABASE_URL"}
    fallback = root / "fallback"
    if mode != "bundle":
        install(fallback)
    # The bundle must work with no system media tools at all. Elsewhere a
    # working PATH copy lets us check which executable actually handled a job.
    env["PATH"] = str(fallback)
    if mode == "path":
        tools = fallback
    if postgres := shutil.which("postgres"):
        env["PRISM_PG_BIN_DIR"] = str(Path(postgres).parent)
    if mode == "override":
        tools = root / "configured tools"
        install(tools)
        env["PRISM_MEDIA_TOOLS_DIR"] = str(tools)
    for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                    "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
        env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"

    env["RUST_LOG"] = "info"
    with patch.object(server, "WORKER_BIN", executable):
        worker, log, base = server.start_worker(env, root / "data", root / "worker.log")
    try:
        api = Api(base)
        if mode == "override":
            (tools / "ffprobe").unlink()
        library = add_library(api, media)
        if mode == "override":
            def probe_failure():
                return next((line for line in (root / "worker.log").read_bytes().splitlines()
                             if b"Cannot start ffprobe" in line), None)

            warning = wait_until(probe_failure, 60, "missing probe diagnostic")
            assert b"PRISM_MEDIA_TOOLS_DIR" in warning
            assert bytes(root) not in warning and api.token.encode() not in warning
            wait_until(lambda: api("GET", "/api/v1/watch/home")["recent_movies"], 60, "named movie")
            install(tools)
            api("POST", f"/api/v1/admin/libraries/{library['id']}/reidentify")
            print("[ok] Missing configured probe produced a redacted warning. Retrying identification")

        def indexed():
            for film in api("GET", "/api/v1/watch/home")["recent_movies"]:
                if film["title"] == FILM:
                    detail = api("GET", "/api/v1/items/" + film["id"])
                    file, = detail["files"]
                    if len(file.get("audio_streams", [])) == 2 and detail.get("trickplay_vtt_artifact_id"):
                        assert file["video_codec"] == "h264" and file["audio_codec"] == "aac"
                        return film["id"]

        item = wait_until(indexed, 120, "stream probe and seek previews")
        assert "software" in api("GET", "/api/v1/admin/system/hwaccel")["backends"]
        request = remux_request(item, 0)
        job = api("POST", "/api/v1/playback/session", request)
        assert "remux" in job["decision_reason"]
        try:
            decode(base + job["native_hls_url"], 440)
        finally:
            api("DELETE", "/api/v1/transcode/" + job["session_id"])
        if tools != fallback:
            assert not (fallback / "operations").exists(), "the worker ignored its installed media tools"
        if tools != packaged:
            assert not (packaged / "operations").exists()
        calls = (tools / "operations").read_text().splitlines()
        assert {"ffprobe -show_streams", "ffmpeg -vf", "ffmpeg hls", "ffmpeg -encoders"}.issubset(calls), calls
        print(f"[ok] {mode} tools probed both tracks, generated previews and played the 440 Hz alternate track")

        # The executable disappears while this worker is still running.
        if mode == "override":
            (tools / "ffmpeg").unlink()
            for action in [("GET", "/api/v1/admin/system/hwaccel"),
                           ("POST", "/api/v1/playback/session", request)]:
                status, _, payload = api(*action, raw=True)
                assert status == 500 and json.loads(payload)["code"] == "transcode_error", status
                assert b"FFmpeg is installed and executable" in payload and b"PRISM_MEDIA_TOOLS_DIR" in payload
                assert bytes(root) not in payload and api.token.encode() not in payload
            assert not list((root / "data" / "transcode").iterdir())
            assert not (fallback / "operations").exists() and not (packaged / "operations").exists()
            install(tools)
            # Failure to enumerate encoders must not veto an actual remux.
            (tools / "reject-list").touch()
            status, _, payload = api("GET", "/api/v1/admin/system/hwaccel", raw=True)
            assert status == 500 and b"could not list its encoders" in payload
            retry = api("POST", "/api/v1/playback/session", request)
            try:
                decode(base + retry["native_hls_url"], 440)
            finally:
                api("DELETE", "/api/v1/transcode/" + retry["session_id"])
            print("[ok] Reinstalled FFmpeg played without restart even when listing encoders failed")
    finally:
        server.stop_worker(worker, log)
    assert worker.returncode == 0
    assert not list((root / "data" / "transcode").iterdir())


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="prism-tools-", dir=os.environ.get("PRISM_TEST_DATA_DIR")) as tmp:
        root = Path(tmp)
        media = root / "media"
        source = movie(media, duration=12, gop=48, size="320x180")
        original = hashlib.sha256(source.read_bytes()).digest()
        for mode in ("standalone", "bundle", "override", "path"):
            with tempfile.TemporaryDirectory(dir=root) as run:
                exercise(Path(run) / mode, media, mode)
        assert hashlib.sha256(source.read_bytes()).digest() == original
