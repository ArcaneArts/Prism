#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source tests/e2e/acceptance_fixtures.sh
build_acceptance_worker
if [[ "$OSTYPE" == darwin* ]]; then
  python3 -Bu tests/e2e/worker_volume.py
else
  echo '[platform] The disposable HFS+ volume test uses macOS disk images.'
fi
python3 -Bu tests/e2e/worker_initdb.py
python3 -Bu tests/e2e/worker_shutdown.py
start_postgres
docker exec "$PG_ID" createdb -U prism port_conflict
python3 -Bu tests/e2e/worker_port.py "$PG_PORT"
start_minio
docker exec "$PG_ID" createdb -U prism analysis
python3 -Bu tests/e2e/worker_analysis.py "$PG_PORT" "$MINIO_PORT"
docker rm -fv "$MINIO_ID" >/dev/null

PYTHONPATH=tests/e2e python3 -Bu - "$PG_PORT" <<'PY'
import fcntl
import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import time
import uuid
from pathlib import Path

from run_phase7_adaptive_e2e import movie
from run_phase7_audio_e2e import Api, add_library, prepare, start_worker, stop_worker, wait_until
from run_phase7_native_hls_e2e import decode

root = Path(os.environ["PRISM_TEST_DATA_DIR"])
data = root / "worker"
media = root / "media"
scratch = data / "transcode"
source = movie(media, duration=12, gop=48, size="320x180")
original = hashlib.sha256(source.read_bytes()).digest()
env = {key: value for key, value in os.environ.items() if not key.startswith("PRISM_")}
env["DATABASE_URL"] = f"postgres://prism:prismpass@127.0.0.1:{int(sys.argv[1])}/prism"
for service in ("TMDB", "MUSICBRAINZ", "COVERART", "OPENLIBRARY", "AUDNEXUS", "AUDIBLE",
                "LRCLIB", "DEEZER", "ITUNES", "TVMAZE"):
    env[f"PRISM_{service}_API_BASE_URL"] = "http://127.0.0.1:9"


def remux_request(item):
    return {
        "item_id": item, "audio_stream_index": 1,
        "capabilities": {"containers": ["mkv"], "audio_codecs": ["aac"], "video_codecs": ["h264"],
                         "supports_s3_direct_decrypt": False},
    }


def play(api, item):
    job = api("POST", "/api/v1/playback/session", remux_request(item))
    assert job["delivery"] == "worker_hls", job["delivery"]
    wait_until(lambda: b"#EXT-X-ENDLIST" in api("GET", job["stream_url"], raw=True)[2], 120, "finished HLS")
    decode(api.base + job["native_hls_url"], 440)
    return job


worker, log, base = start_worker(env, data, root / "first.log")
try:
    api = Api(base)
    add_library(api, media)
    item = prepare(api)
    job = play(api, item)
    abandoned = scratch / job["session_id"]
    assert abandoned.stat().st_mode & 0o777 == 0o700
    assert (abandoned / ".prism-hls").is_file()
    marker_url = job["stream_url"].rsplit("/", 1)[0] + "/.prism-hls"
    assert api("GET", marker_url, raw=True)[0] == 400
    segments = list(abandoned.glob("*.m4s"))
    assert len(segments) >= 2
    size = sum(segment.stat().st_size for segment in segments)
    peer, peer_log, _ = start_worker(env, data, root / "overlap.log")
    try:
        decode(api.base + job["native_hls_url"], 440)
        print("[ok] overlapping startup left the live replay playable")
    finally:
        stop_worker(peer, peer_log)
    assert peer.returncode == 0
    worker.kill()
    assert worker.wait(timeout=60) == -signal.SIGKILL
finally:
    stop_worker(worker, log)

assert abandoned.is_dir()
print(f"[crash] {len(segments)} abandoned segments, {size} bytes")
other = scratch / str(uuid.uuid4())
other.mkdir()
(other / "index.m3u8").write_bytes(b"unowned")
link = scratch / str(uuid.uuid4())
link.symlink_to(media, target_is_directory=True)
worker, log, base = start_worker(env, data, root / "restart.log")
try:
    api = Api(base, api.token)
    assert not abandoned.exists(), "private HLS files survived restart"
    assert (other / "index.m3u8").read_bytes() == b"unowned" and link.is_symlink()
    assert api("GET", job["stream_url"], raw=True)[0] == 404
    fresh = play(api, item)
    assert fresh["session_id"] != job["session_id"]
finally:
    stop_worker(worker, log)

assert worker.returncode == 0 and set(scratch.iterdir()) == {other, link}
assert hashlib.sha256(source.read_bytes()).digest() == original
print("[ok] old HLS removed and refused, fresh 440 Hz playback, source and unrelated paths unchanged")

lock = root / "encoder.lock"
limited = root / "limit-output"
wrapper = root / "ffmpeg"
wrapper.write_text(f"""#!{sys.executable}
import fcntl, os, subprocess, sys
binary = {shutil.which('ffmpeg')!r}
args = sys.argv[1:]
if 'hls' in args and os.path.exists({str(limited)!r}):
    import resource, signal
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    resource.setrlimit(resource.RLIMIT_FSIZE, (65536, 65536))
if 'libvpx-vp9' in args and 'hls' in args:
    parent = subprocess.check_output(['ps', '-ww', '-p', str(os.getppid()), '-o', 'command='])
    assert parent.strip().endswith(b'prism-worker --prism-supervise-hls')
    lease = open({str(lock)!r}, 'wb')
    fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
    os.set_inheritable(lease.fileno(), True)
    index = args.index('-i')
    args[index:index] = ['-readrate', '1']
os.execv(binary, [binary, *args])
""")
wrapper.chmod(0o700)
paced = {**env, "PATH": f"{root}{os.pathsep}{env['PATH']}"}


worker, log, base = start_worker(paced, data, root / "short.log")
try:
    api = Api(base, api.token)
    limited.touch()
    status, _, payload = api("POST", "/api/v1/playback/session", remux_request(item), raw=True)
    limited.unlink()
    if status == 200:
        broken = json.loads(payload)
        result = subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", api.base + broken["native_hls_url"],
            "-f", "null", "-",
        ], capture_output=True, timeout=60)
        sizes = [segment.stat().st_size for segment in (scratch / broken["session_id"]).glob("*.m4s")]
        raise AssertionError(f"published short HLS: HTTP 200, segment sizes={sizes}, decode exit={result.returncode}")
    assert status == 500 and json.loads(payload)["code"] == "transcode_error", status
    assert b"free space" in payload and bytes(root) not in payload and api.token.encode() not in payload
    assert set(scratch.iterdir()) == {other, link}
    previous = play(api, item)
    replay = play(api, item)
    directory = scratch / replay["session_id"]
    segment = directory / "seg_00001.m4s"
    with segment.open("r+b") as handle:
        handle.truncate(segment.stat().st_size - 1)
    native = replay["native_hls_url"].rsplit("/", 1)[0] + "/" + segment.name
    status, _, payload = api("GET", native, raw=True)
    assert status == 500 and json.loads(payload)["code"] == "transcode_error", status
    assert bytes(root) not in payload and api.token.encode() not in payload
    wait_until(lambda: not directory.exists(), 3, "damaged replay cleanup")
    assert api("GET", replay["stream_url"], raw=True)[0] == 404
    dashboard = "/api/v1/admin/dashboard/now-playing"
    rows = api("GET", dashboard)
    assert len(rows) == 1 and rows[0]["transcode_session_id"] == previous["session_id"]
    assert not rows[0].get("transcode_failure") and rows[0]["state"] == "playing"
    decode(api.base + previous["native_hls_url"], 440)
    api("DELETE", "/api/v1/transcode/" + previous["session_id"])
    rows = api("GET", dashboard)
    assert len(rows) == 1 and rows[0]["id"] == replay["session_id"] and rows[0]["state"] == "failed"
    assert rows[0]["transcode_failure"] == json.loads(payload)["message"] and b"transcode disk" in payload
    play(api, item)
finally:
    stop_worker(worker, log)
assert worker.returncode == 0 and set(scratch.iterdir()) == {other, link}
assert hashlib.sha256(source.read_bytes()).digest() == original
print("[ok] short writes and one-byte replay damage refused; fresh 440 Hz playback without restart")


def encoder_exited():
    with lock.open("rb") as lease:
        try:
            fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        return True


def encode(api):
    request = remux_request(item)
    request["capabilities"]["video_codecs"] = ["vp9"]
    job = api("POST", "/api/v1/playback/session", request)
    assert job["delivery"] == "worker_hls" and not encoder_exited()
    playlist = api("GET", job["stream_url"], raw=True)[2]
    assert b"seg_00000.m4s" in playlist and b"#EXT-X-ENDLIST" not in playlist
    return job


worker, log, base = start_worker(paced, data, root / "encoding.log")
try:
    api = Api(base, api.token)
    damaged = encode(api)
    running = scratch / damaged["session_id"]
    with (running / "init.mp4").open("r+b") as handle:
        handle.truncate(16)
    init = damaged["stream_url"].rsplit("/", 1)[0] + "/init.mp4"
    status, _, payload = api("GET", init, raw=True)
    assert status == 500 and json.loads(payload)["code"] == "transcode_error", status
    assert encoder_exited() and not running.exists()
    print("[ok] damaged initialization file rejected during live playback; encoder stopped")
    stopped = encode(api)
    api("DELETE", "/api/v1/transcode/" + stopped["session_id"])
    assert encoder_exited() and not (scratch / stopped["session_id"]).exists()
    interrupted = encode(api)
    partial = scratch / interrupted["session_id"]
    start = time.monotonic()
    worker.kill()
    assert worker.wait(timeout=60) == -signal.SIGKILL
    wait_until(encoder_exited, 20, "FFmpeg exit after worker SIGKILL", 0.02)
    elapsed = time.monotonic() - start
    print(f"[crash] VP9 encoder released its lock in {elapsed:.2f}s; segments={len(list(partial.glob('*.m4s')))}")
    assert elapsed < 2 and not (partial / "seg_00001.m4s").exists(), "FFmpeg continued encoding after worker death"
finally:
    stop_worker(worker, log)

worker, log, base = start_worker(paced, data, root / "after-encoding.log")
try:
    api = Api(base, api.token)
    assert not partial.exists() and api("GET", interrupted["stream_url"], raw=True)[0] == 404
    play(api, item)
    encode(api)
finally:
    stop_worker(worker, log)
assert worker.returncode == 0 and encoder_exited() and set(scratch.iterdir()) == {other, link}
print("[ok] explicit stop, SIGKILL and SIGTERM released FFmpeg, restart cleaned up and decoded 440 Hz")

empty = root / "empty"
empty.mkdir()
worker, log, base = start_worker({**env, "PATH": str(empty)}, data, root / "missing.log")
try:
    api = Api(base, api.token)
    status, _, payload = api("POST", "/api/v1/playback/session", remux_request(item), raw=True)
    assert status == 500 and json.loads(payload)["code"] == "transcode_error"
    assert b"FFmpeg is installed and executable" in payload
    assert bytes(root) not in payload and api.token.encode() not in payload
    assert set(scratch.iterdir()) == {other, link}
finally:
    stop_worker(worker, log)
assert worker.returncode == 0
print("[ok] missing FFmpeg reported an actionable error without paths, tokens or abandoned output")

blocked = root / "scratch volume"
blocked.write_bytes(b"unrelated file")
custom = blocked / "Prism HLS"
env["PRISM_TRANSCODE_TEMP_DIR"] = str(custom)
worker, log, base = start_worker(env, data, root / "blocked.log")
try:
    api = Api(base, api.token)
    endpoint = "/api/v1/playback/session"
    direct = api("POST", endpoint, {
        "item_id": item, "capabilities": {"containers": ["mp4"], "audio_codecs": ["aac"],
        "video_codecs": ["h264"], "supports_s3_direct_decrypt": False},
    })
    assert direct["delivery"] == "worker_stream"
    assert hashlib.sha256(api("GET", direct["stream_url"], raw=True)[2]).digest() == original
    for attempt in range(3):
        status, _, payload = api("POST", endpoint, remux_request(item), raw=True)
        assert status == 500, f"blocked scratch returned {status}"
        assert json.loads(payload)["code"] == "transcode_error" and bytes(root) not in payload
        assert b"check the path" in payload and b"os error" not in payload
    assert blocked.read_bytes() == b"unrelated file" and set(scratch.iterdir()) == {other, link}
    blocked.unlink()
    repaired = play(api, item)
    assert (custom / repaired["session_id"] / "index.m3u8").is_file()
finally:
    stop_worker(worker, log)
assert worker.returncode == 0 and not list(custom.iterdir())
print("[ok] byte-exact direct play, three failed conversions, then live recovery on the configured volume")

override = root / "50%done" / "CLI location"
worker, log, base = start_worker(env, data, root / "override.log", "--transcode-temp-dir", str(override))
try:
    api = Api(base, api.token)
    oldest = play(api, item)
    oldest_dir = override / oldest["session_id"]
    selected = play(api, item)
    assert (override / selected["session_id"] / "index.m3u8").is_file()
    assert not list(custom.iterdir()) and set(scratch.iterdir()) == {other, link}
    settings = "/api/v1/admin/settings/transcode"
    defaults = api("GET", settings)
    assert defaults["idle_timeout_minutes"] == 15 and defaults["temp_cache_max_mb"] == 4096
    api("PUT", settings, {**defaults, "idle_timeout_minutes": 1})
    stale = play(api, item)
    # Decoding ends some time after its last read. Read once more to know when the minute began.
    before_read = time.monotonic()
    assert api("GET", stale["stream_url"], raw=True)[0] == 200
    last_read = time.monotonic()
    stale_dir = override / stale["session_id"]
    active = play(api, item)
    assert api("DELETE", settings) == defaults
    restored = play(api, item)
    time.sleep(max(0, last_read + 30 - time.monotonic()))
    assert stale_dir.is_dir()
    assert api("GET", stale["stream_url"].rsplit("/", 1)[0] + "/.prism-hls", raw=True)[0] == 400
    segment = active["stream_url"].rsplit("/", 1)[0] + "/seg_00000.m4s"
    status, _, payload = api("GET", segment, raw=True)
    assert status == 200 and payload == (override / active["session_id"] / "seg_00000.m4s").read_bytes()
    wait_until(lambda: not stale_dir.exists(), 40, "one-minute idle cleanup")
    expired = time.monotonic()
    elapsed = expired - last_read
    assert expired - before_read >= 60 and elapsed < 70, elapsed
    status, _, body = api("GET", stale["stream_url"], raw=True)
    assert status == 410 and json.loads(body)["code"] == "transcode_expired", status
    for retained in (selected, active, restored):
        decode(api.base + retained["native_hls_url"], 440)
    print(f"[ok] idle replay expired in {elapsed:.2f}s; refreshed, original and reset replays decoded 440 Hz")
    assert oldest_dir.is_dir()
    replay_bytes = sum(path.stat().st_size for path in oldest_dir.iterdir() if path.suffix in (".m4s", ".mp4", ".m3u8"))
    mib = 1024 * 1024
    budget = (4 * replay_bytes + mib - 1) // mib
    assert 4 * replay_bytes <= budget * mib < 5 * replay_bytes
    api("PUT", settings, {**defaults, "temp_cache_max_mb": budget})
    fresh = play(api, item)
    wait_until(lambda: not oldest_dir.exists(), 3, "oldest idle replay eviction")
    assert api("GET", oldest["stream_url"], raw=True)[0] == 410
    for retained in (selected, active, restored, fresh):
        decode(api.base + retained["native_hls_url"], 440)
    assert api("DELETE", settings) == defaults
    print(f"[ok] {budget} MiB cache retired only the oldest replay; four {replay_bytes}-byte streams decoded 440 Hz")
finally:
    stop_worker(worker, log)
assert worker.returncode == 0 and not list(override.iterdir())
assert hashlib.sha256(source.read_bytes()).digest() == original
print("[ok] CLI override won over environment, SIGTERM cleaned only its own output")
PY
finish_acceptance
