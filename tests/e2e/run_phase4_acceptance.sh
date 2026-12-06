#!/usr/bin/env bash
# Prism Phase 4 (Part A) acceptance: re-runs the complete Phase 3 suite (which re-runs Phases 1
# and 2), then every Phase 4 check on its own:
#   - prism-cli backup / restore / escrow against a live worker and Docker MinIO;
#   - the metrics, comics, offline, cast, device-code and car worker suites;
#   - web unit tests (comic archive, offline reconcile, player engine, spatial nav, mobile adapter);
#   - the desktop crate with the libmpv engine and its headless mpv test;
#   - Android (plugin JVM tests incl. Android Auto, assembleDebug, Leanback and car manifest
#     entries), the iOS Simulator build with CarPlay, PrismNativeCore Swift tests;
#   - the Apple TV app: Swift tests against a live temp worker, the tvOS Simulator build and an
#     XCUITest smoke test (code sign-in, then Home) in a headless tvOS Simulator;
#   - the Phase 4 Playwright suite (metrics, comics, offline rules, casting, TV mode, engine).
# It ends with the disk budget and the cleanup audit. Everything runs headless: no browser
# windows; the only Simulator booted is the tvOS one `xcodebuild test` runs headless.
set -euo pipefail
export LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

TEST_DATA_DIR="$ROOT_DIR/.prism-test-data"
CAP_KB=26214400 # 25 GiB hard cap
MINIO_PORT=19004
SKIP_PHASE3="${PRISM_SKIP_PHASE3:-0}"
BUILD_TMP="$(mktemp -d "${TMPDIR:-/tmp}/prism-test-p4build.XXXXXX")"

cleanup() {
  echo "[cleanup] Removing prism-test-* Docker resources, build temp dirs and .prism-test-data..."
  local ids
  ids="$(docker ps -aq --filter name=prism-test- 2>/dev/null || true)"
  [ -n "$ids" ] && docker rm -f -v $ids >/dev/null 2>&1 || true
  ids="$(docker network ls -q --filter name=prism-test 2>/dev/null || true)"
  [ -n "$ids" ] && docker network rm $ids >/dev/null 2>&1 || true
  ids="$(docker volume ls -q --filter name=prism-test 2>/dev/null || true)"
  [ -n "$ids" ] && docker volume rm -f $ids >/dev/null 2>&1 || true
  rm -rf "$TEST_DATA_DIR" "$BUILD_TMP"
  echo "[cleanup] Done."
}
trap cleanup EXIT

disk_check() {
  local used=0
  if [ -d "$TEST_DATA_DIR" ]; then
    used="$(du -sk "$TEST_DATA_DIR" | awk '{print $1}')"
  fi
  echo "[disk] $1: .prism-test-data = ${used} KiB (cap ${CAP_KB} KiB = 25 GiB)"
  if [ "$used" -ge "$CAP_KB" ]; then
    echo "ERROR: .prism-test-data exceeded the 25 GiB cap!" >&2
    exit 1
  fi
}

GIT_STATUS_BEFORE="$(git status --porcelain)"

if [ "$SKIP_PHASE3" = "1" ]; then
  echo "[note] PRISM_SKIP_PHASE3=1: skipping the Phase 1-3 suites (local iteration only)."
else
  echo "=================================================================="
  echo "=== PHASES 1-3: full acceptance suites                         ==="
  echo "=================================================================="
  bash tests/e2e/run_phase3_acceptance.sh
fi

echo "=== P4.1 Docker MinIO for the prism-cli encrypted S3 round trip ==="
docker rm -f -v prism-test-minio4 >/dev/null 2>&1 || true
docker run -d --name prism-test-minio4 -p "$MINIO_PORT:9000" \
  -e MINIO_ROOT_USER=prismminio -e MINIO_ROOT_PASSWORD=prismminiosecret \
  cgr.dev/chainguard/minio:latest server /tmp/minio-data >/dev/null
for _ in $(seq 1 120); do
  if curl -sf "http://127.0.0.1:$MINIO_PORT/minio/health/live" >/dev/null; then
    echo "[ok] MinIO is ready"
    break
  fi
  sleep 0.5
done

echo "=== P4.2 prism-cli: backup, verify, restore, wrong passphrase, key escrow ==="
PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:$MINIO_PORT" \
PRISM_TEST_MINIO_BUCKET="prism-p4-cli" \
PRISM_TEST_MINIO_ACCESS_KEY="prismminio" \
PRISM_TEST_MINIO_SECRET_KEY="prismminiosecret" \
  cargo test -p prism-cli
docker rm -f -v prism-test-minio4 >/dev/null 2>&1 || true

echo "=== P4.3 Phase 4 worker suites ==="
for t in metrics_test comics_test offline_test cast_test device_auth_test car_test; do
  echo "--- $t"
  cargo test -p prism-worker-lib --test "$t"
done
cargo test -p prism-media --test comic_test
cargo test -p prism-worker-lib --lib

echo "=== P4.4 Web unit tests (comic archive, offline reconcile, player engine, TV nav, car) ==="
pnpm test

echo "=== P4.5 Desktop: libmpv engine clippy + headless mpv test ==="
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --test mpv_headless -- --nocapture

echo "=== P4.6 Web build (embedded dist for the worker and the mobile shells) ==="
pnpm --filter @prism/web build

echo "=== P4.7 Android: plugin JVM tests (Android Auto) + assembleDebug (Leanback, car) ==="
sh apps/mobile/scripts/build-android.sh
MERGED="apps/mobile/android/app/build/intermediates/merged_manifest/debug/processDebugMainManifest/AndroidManifest.xml"
for want in android.intent.category.LEANBACK_LAUNCHER android.software.leanback \
            art.arcane.prism.mobilenative.PrismCarService androidx.media3.session.MediaLibraryService \
            com.google.android.gms.car.application; do
  if ! grep -q "$want" "$MERGED"; then
    echo "ERROR: merged Android manifest is missing $want" >&2
    exit 1
  fi
done
echo "[ok] merged manifest has the Leanback launcher, PrismCarService and the car metadata"

echo "=== P4.8 iOS: PrismNativeCore Swift tests + Simulator build with CarPlay ==="
swift test --package-path packages/mobile-native/ios/PrismNativeCore
PRISM_IOS_DERIVED_DATA="$BUILD_TMP/ios-dd" sh apps/mobile/scripts/build-ios-simulator.sh

echo "=== P4.9 Apple TV: PrismTVCore Swift tests vs a live temp worker, tvOS build + on-screen smoke ==="
cargo build --bin prism-worker
PRISM_TVOS_DERIVED_DATA="$BUILD_TMP/tvos-dd" bash apps/tv-apple/scripts/build-tvos-simulator.sh

echo "=== P4.10 Headless Playwright: Phase 4 web E2E ==="
PRISM_TEST_DATA_DIR="$TEST_DATA_DIR" python3 -u tests/e2e/run_phase4_web_e2e.py
disk_check "after Phase 4 web E2E"

echo "=== FINAL: mandatory cleanup audit ==="
cleanup
FAILED=0
LEFT="$(docker ps -aq --filter name=prism-test- 2>/dev/null; docker volume ls -q --filter name=prism-test 2>/dev/null; docker network ls -q --filter name=prism-test 2>/dev/null)"
if [ -n "$LEFT" ]; then
  echo "AUDIT FAIL: leaked prism-test Docker resources: $LEFT" >&2
  FAILED=1
fi
if pgrep -fl 'target/(debug|release)/prism-(worker|relay)' >&2; then
  echo "AUDIT FAIL: stray prism-worker / prism-relay processes" >&2
  FAILED=1
fi
# The user's own dev worker (.prism-dev) may be running; only test clusters count.
if pgrep -fl -- '-D .*/pgdata' | grep -v '/.prism-dev/' >&2; then
  echo "AUDIT FAIL: stray embedded PostgreSQL processes" >&2
  FAILED=1
fi
if [ -e "$TEST_DATA_DIR" ] || [ -e "$BUILD_TMP" ]; then
  echo "AUDIT FAIL: $TEST_DATA_DIR or $BUILD_TMP still exists" >&2
  FAILED=1
fi
GIT_STATUS_AFTER="$(git status --porcelain)"
if [ "$GIT_STATUS_AFTER" != "$GIT_STATUS_BEFORE" ]; then
  echo "AUDIT FAIL: acceptance run changed the working tree:" >&2
  diff <(echo "$GIT_STATUS_BEFORE") <(echo "$GIT_STATUS_AFTER") >&2 || true
  FAILED=1
fi
if [ "$FAILED" -ne 0 ]; then
  exit 1
fi
echo "[audit] 0 prism-test Docker resources, 0 stray worker/relay/embedded-PG processes, test data and build temp removed, working tree unchanged"

echo "=== ALL PHASE 1 + 2 + 3 + 4 ACCEPTANCE CHECKS PASSED! ==="
