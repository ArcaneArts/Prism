#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

TEST_DATA_DIR="$ROOT_DIR/.prism-test-data"
PD_DIR="$TEST_DATA_DIR/public-domain"

cleanup() {
  echo "[cleanup] Stopping and removing Docker test containers & temp data..."
  docker rm -f -v prism-test-minio prism-test-pg prism-test-relay prism-test-worker >/dev/null 2>&1 || true
  docker network rm prism-test-net >/dev/null 2>&1 || true
  rm -rf "$TEST_DATA_DIR"
  echo "[cleanup] Done."
}
trap cleanup EXIT

echo "=== 1. Static analysis & OpenAPI/TS codegen ==="
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
pnpm generate:api
pnpm typecheck
pnpm test
pnpm build

echo "=== 2. Prepare compact public-domain media test corpus (< 25 GB cap) ==="
mkdir -p "$PD_DIR"
PD_MOVIE="$PD_DIR/Big.Buck.Bunny.2008.mp4"
if ! curl -fsSL --max-time 25 \
  "https://download.blender.org/peach/bigbuckbunny_movies/BigBuckBunny_320x180.mp4" \
  -o "$PD_MOVIE" 2>/dev/null; then
  # Fallback to compact local H.264/AAC MP4 fixture if external mirror is unreachable
  ffmpeg -y -loglevel error \
    -f lavfi -i testsrc=duration=4:size=320x180:rate=24 \
    -f lavfi -i sine=frequency=440:duration=4 \
    -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart \
    "$PD_MOVIE"
fi
ffprobe -v error -show_entries format=duration,size -of default=nw=1 "$PD_MOVIE"
DATA_KB="$(du -sk "$TEST_DATA_DIR" | awk '{print $1}')"
echo "[disk] .prism-test-data usage: ${DATA_KB} KiB (cap: 26214400 KiB = 25 GiB)"
if [ "$DATA_KB" -ge 26214400 ]; then
  echo "ERROR: .prism-test-data exceeded 25 GiB cap!" >&2
  exit 1
fi

echo "=== 3. Spin up ephemeral Docker PostgreSQL 16 + MinIO ==="
docker rm -f -v prism-test-minio prism-test-pg >/dev/null 2>&1 || true
docker run -d --name prism-test-pg \
  -p 15432:5432 \
  -e POSTGRES_USER=prism \
  -e POSTGRES_PASSWORD=prismpass \
  -e POSTGRES_DB=prism \
  postgres:16-alpine >/dev/null

docker run -d --name prism-test-minio \
  -p 19002:9000 \
  -e MINIO_ROOT_USER=prismminio \
  -e MINIO_ROOT_PASSWORD=prismminiosecret \
  cgr.dev/chainguard/minio:latest server /tmp/minio-data >/dev/null

for i in $(seq 1 60); do
  if docker exec prism-test-pg pg_isready -U prism -d prism >/dev/null 2>&1 \
     && curl -sf http://127.0.0.1:19002/minio/health/live >/dev/null; then
    echo "[ok] Docker Postgres & MinIO are ready"
    break
  fi
  sleep 0.5
done

echo "=== 4. Full Rust workspace test suite (embedded PG + external PG + MinIO S3 + HLS + 1:1 Relay) ==="
PRISM_TEST_EXTERNAL_PG_URL="postgres://prism:prismpass@127.0.0.1:15432/prism" \
PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:19002" \
PRISM_TEST_MINIO_BUCKET="prism-acceptance-test" \
PRISM_TEST_MINIO_ACCESS_KEY="prismminio" \
PRISM_TEST_MINIO_SECRET_KEY="prismminiosecret" \
cargo test --workspace

echo "=== 5. Tauri v2 Desktop daemon + native loopback AES-256-GCM S3 decryptor tests (w/ MinIO) ==="
PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:19002" \
PRISM_TEST_MINIO_BUCKET="prism-desktop-acceptance" \
PRISM_TEST_MINIO_ACCESS_KEY="prismminio" \
PRISM_TEST_MINIO_SECRET_KEY="prismminiosecret" \
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml

echo "=== 6. Headless Playwright Web E2E against live prism-worker + embedded UI + MinIO ==="
# Release ports cleanly before Playwright test spawns its own MinIO/worker or reuse
docker rm -f -v prism-test-minio prism-test-pg >/dev/null 2>&1 || true
cargo build --bin prism-worker

echo "=== 6a. Real public-domain media passive scan + non-destructive inode check + Range playback ==="
PD_MOVIE="$PD_MOVIE" PD_DIR="$PD_DIR" TEST_DATA_DIR="$TEST_DATA_DIR" python3 - <<'PY'
import json, os, signal, socket, subprocess, time, urllib.request

pd_movie = os.environ["PD_MOVIE"]
pd_dir = os.environ["PD_DIR"]
worker_data = os.path.join(os.environ["TEST_DATA_DIR"], "pd-worker")
os.makedirs(worker_data, exist_ok=True)
orig_stat = os.stat(pd_movie)

with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]

env = os.environ.copy()
env["PRISM_BIND_ADDR"] = f"127.0.0.1:{port}"
env["PRISM_DATA_DIR"] = worker_data
# Keyless catalogs point nowhere: tests never call the real services.
for _svc in ("DEEZER", "ITUNES", "TVMAZE", "AUDIBLE", "LRCLIB"):
    env[f"PRISM_{_svc}_API_BASE_URL"] = "http://127.0.0.1:9"
proc = subprocess.Popen(["./target/debug/prism-worker"], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
base = f"http://127.0.0.1:{port}"

def req(method, path, body=None, headers=None):
    hdrs = dict(headers or {})
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        hdrs["Content-Type"] = "application/json"
    r = urllib.request.Request(base + path, data=data, headers=hdrs, method=method)
    with urllib.request.urlopen(r, timeout=15) as resp:
        return resp.status, resp.read(), dict(resp.headers)

try:
    for _ in range(60):
        try:
            st, _, _ = req("GET", "/api/v1/info")
            if st == 200:
                break
        except Exception:
            time.sleep(0.25)
    else:
        raise RuntimeError("prism-worker failed to start for public-domain check")

    _, raw, _ = req("POST", "/api/v1/auth/bootstrap", {
        "setup_token": None, "username": "admin", "display_name": "Admin",
        "password": "pd-password-123", "worker_display_name": "PD Test"
    })
    tok = json.loads(raw)["access_token"]
    hdr = {"Authorization": f"Bearer {tok}"}

    _, raw, _ = req("POST", "/api/v1/admin/sources", {
        "name": "Public Domain Local", "driver_kind": "local_fs",
        "storage_connection_id": None, "encrypt_s3": False,
        "s3_filename_mode": "object_id", "root_path_or_prefix": pd_dir,
        "access_mode": "read_only", "watch_enabled": False
    }, headers=hdr)
    src_id = json.loads(raw)["id"]

    _, raw, _ = req("POST", "/api/v1/admin/libraries", {
        "name": "Public Domain Movies", "content_type": "movies",
        "description": None, "default_upload_source_id": None,
        "default_upload_subpath": None,
        "sources": [{"source_id": src_id, "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False}]
    }, headers=hdr)
    req("POST", f"/api/v1/admin/sources/{src_id}/scan", {}, headers=hdr)

    _, raw, _ = req("GET", "/api/v1/pending", headers=hdr)
    pending = json.loads(raw)
    match = [p for p in pending if p["filename"] == "Big.Buck.Bunny.2008.mp4"]
    assert match, f"missing PD movie in pending: {pending}"
    item_id = match[0]["item_id"]

    # Negotiate playback session and verify RFC 9110 Range playback matches exact bytes on disk
    _, raw, _ = req("POST", "/api/v1/playback/session", {
        "item_id": item_id,
        "media_file_id": None,
        "start_position_ms": 0,
        "audio_stream_index": None,
        "subtitle_stream_index": None,
        "capabilities": {
            "containers": ["mp4"],
            "video_codecs": ["h264"],
            "audio_codecs": ["aac"],
            "supports_s3_direct_decrypt": True,
            "max_bitrate_bps": None
        }
    }, headers=hdr)
    sess = json.loads(raw)
    assert sess["delivery"] == "worker_stream", f"expected worker_stream for local MP4, got {sess}"
    st, chunk, _ = req("GET", sess["stream_url"], headers={**hdr, "Range": "bytes=0-4095"})
    assert st == 206 and len(chunk) == 4096
    with open(pd_movie, "rb") as f:
        assert f.read(4096) == chunk

    # Verify non-destructive guarantee: exact same path, size, and inode!
    after_stat = os.stat(pd_movie)
    assert after_stat.st_ino == orig_stat.st_ino and after_stat.st_size == orig_stat.st_size
    print(f"[ok] Real public-domain MP4 ({orig_stat.st_size} bytes) scanned, playable in Pending, untouched inode={orig_stat.st_ino}")
finally:
    proc.send_signal(signal.SIGTERM)
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
PY

echo "=== 6b. Headless Playwright Web E2E ==="
python3 tests/e2e/run_web_e2e.py

echo "=== ALL PHASE 1 ACCEPTANCE CHECKS PASSED! ==="
