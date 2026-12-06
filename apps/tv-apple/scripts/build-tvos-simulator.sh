#!/usr/bin/env bash
# Headless build + test suite for the Apple TV SwiftUI app (`apps/tv-apple`):
#   1. Runs `PrismNativeCore` Swift tests (shared PrismCrypt + LoopbackDecryptServer).
#   2. Runs `PrismTVCore` Swift unit tests + live temp-worker smoke test (device-code auth,
#      Watch Home shelves, movie detail, direct stream + progress heartbeat).
#   3. Builds `PrismTV.app` for tvOS Simulator with `CODE_SIGNING_ALLOWED=NO`.
#   4. On-screen smoke test (XCUITest via `xcodebuild test`, simulator booted headless): sign in
#      with the code the app shows, then Home loads the temp worker's movie. Screenshots land in
#      `PRISM_TV_SHOT_DIR` when set.
set -euo pipefail
export LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8

APP_DIR="$(cd "$(dirname "$0")/.." && pwd)"
REPO_ROOT="$(cd "$APP_DIR/../.." && pwd)"

echo "=== TVOS.1 PrismNativeCore Swift tests ==="
swift test --package-path "$REPO_ROOT/packages/mobile-native/ios/PrismNativeCore"

echo "=== TVOS.2 PrismTVCore Swift tests + live temp-worker smoke ==="
WORKER_BIN="$REPO_ROOT/target/debug/prism-worker"
TMP_DIR=""
WORKER_PID=""
cleanup_worker() {
  if [ -n "$WORKER_PID" ] && kill -0 "$WORKER_PID" 2>/dev/null; then
    kill -TERM "$WORKER_PID" 2>/dev/null || true
    wait "$WORKER_PID" 2>/dev/null || true
  fi
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR"
  fi
}
trap cleanup_worker EXIT

if [ -x "$WORKER_BIN" ]; then
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/prism-tvos-smoke.XXXXXX")"
  MEDIA_DIR="$TMP_DIR/media/Movies/Starlight (2024)"
  mkdir -p "$MEDIA_DIR"
  ffmpeg -y -hide_banner -loglevel error \
    -f lavfi -i testsrc=duration=4:size=320x180:rate=24 \
    -f lavfi -i sine=frequency=440:duration=4 \
    -c:v libx264 -pix_fmt yuv420p -movflags +faststart \
    -c:a aac -b:a 64k \
    "$MEDIA_DIR/Starlight (2024) {tmdb-88801}.mp4"

  PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')"
  PRISM_BIND_ADDR="127.0.0.1:$PORT" \
  PRISM_DATA_DIR="$TMP_DIR/data" \
  PRISM_TMDB_API_BASE_URL="http://127.0.0.1:9" \
    "$WORKER_BIN" >"$TMP_DIR/worker.log" 2>&1 &
  WORKER_PID="$!"

  BASE="http://127.0.0.1:$PORT"
  for _ in $(seq 1 80); do
    if curl -fsS "$BASE/api/v1/info" >/dev/null 2>&1; then break; fi
    sleep 0.25
  done

  TOKEN="$(python3 - "$BASE" "$TMP_DIR/media" <<'PY'
import json, sys, time, urllib.request
base, media = sys.argv[1], sys.argv[2]
def call(method, path, body=None, tok=None):
    req = urllib.request.Request(base + path, method=method,
        data=None if body is None else json.dumps(body).encode(),
        headers={"Content-Type": "application/json", **({"Authorization": f"Bearer {tok}"} if tok else {})})
    with urllib.request.urlopen(req, timeout=20) as r:
        raw = r.read()
        return json.loads(raw) if raw else None
auth = call("POST", "/api/v1/auth/bootstrap", {
    "setup_token": None, "username": "admin", "display_name": "Admin",
    "password": "tv-smoke-password", "worker_display_name": "TV Smoke",
})
tok = auth["access_token"]
src = call("POST", "/api/v1/admin/sources", {
    "name": "Local", "driver_kind": "local_fs", "storage_connection_id": None,
    "encrypt_s3": False, "s3_filename_mode": "plaintext", "root_path_or_prefix": media,
    "access_mode": "read_only", "watch_enabled": False,
}, tok)
call("POST", "/api/v1/admin/libraries", {
    "name": "TV Movies", "content_type": "movies", "description": None,
    "default_upload_source_id": None, "default_upload_subpath": None,
    "sources": [{"source_id": src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": False}],
}, tok)
for _ in range(80):
    home = call("GET", "/api/v1/watch/home", tok=tok)
    if home.get("recent_movies"):
        break
    time.sleep(0.25)
else:
    raise SystemExit("movie was not scanned in time")
print(tok)
PY
)"
  PRISM_TV_WORKER_URL="$BASE" PRISM_TV_ADMIN_TOKEN="$TOKEN" \
    swift test --package-path "$APP_DIR/PrismTVCore"
else
  swift test --package-path "$APP_DIR/PrismTVCore"
fi

echo "=== TVOS.3 xcodebuild for tvOS Simulator (CODE_SIGNING_ALLOWED=NO) ==="
cd "$APP_DIR"
if command -v xcodegen >/dev/null 2>&1 && [ ! -d PrismTV.xcodeproj ]; then
  xcodegen generate --quiet
fi
xcodebuild \
  -project PrismTV.xcodeproj \
  -scheme PrismTV \
  -configuration Debug \
  -sdk appletvsimulator \
  -destination 'generic/platform=tvOS Simulator' \
  -derivedDataPath "${PRISM_TVOS_DERIVED_DATA:-DerivedData}" \
  CODE_SIGNING_ALLOWED=NO \
  build

echo "=== TVOS.4 On-screen smoke: code sign-in, then Home from the temp worker (XCUITest) ==="
if [ -n "$WORKER_PID" ]; then
  SIM_NAME="${PRISM_TVOS_SIMULATOR:-Apple TV 4K (3rd generation) (at 1080p)}"
  TEST_RUNNER_PRISM_TV_WORKER_URL="$BASE" \
  TEST_RUNNER_PRISM_TV_ADMIN_TOKEN="$TOKEN" \
  TEST_RUNNER_PRISM_TV_SHOT_DIR="${PRISM_TV_SHOT_DIR:-}" \
  xcodebuild \
    -project PrismTV.xcodeproj \
    -scheme PrismTV \
    -configuration Debug \
    -destination "platform=tvOS Simulator,name=$SIM_NAME" \
    -derivedDataPath "${PRISM_TVOS_DERIVED_DATA:-DerivedData}" \
    -resultBundlePath "$TMP_DIR/smoke.xcresult" \
    CODE_SIGNING_ALLOWED=NO \
    test
  xcrun simctl shutdown "$SIM_NAME" >/dev/null 2>&1 || true
else
  echo "[skip] no target/debug/prism-worker: build it to run the on-screen smoke test"
fi
echo "=== Apple TV (tvOS Simulator) build + tests passed! ==="
