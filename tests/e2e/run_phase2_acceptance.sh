#!/usr/bin/env bash
# Prism Phase 2 end-to-end acceptance: re-runs the complete Phase 1 suite, then every Phase 2 check
# (all 6 media types on Web, Swift + Kotlin PrismCrypt v1 cross-language vectors, headless iOS
# xcodebuild, Android build) and finishes with a mandatory resource / disk cleanup audit.
# Everything runs headless: no browser windows, no Simulator/emulator, no foreground apps.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

TEST_DATA_DIR="$ROOT_DIR/.prism-test-data"
CAP_KB=26214400 # 25 GiB hard cap

MOBILE_BUILD_DIRS=(
  "$ROOT_DIR/apps/mobile/android/app/build"
  "$ROOT_DIR/apps/mobile/android/build"
  "$ROOT_DIR/apps/mobile/android/.gradle"
  "$ROOT_DIR/apps/mobile/android/capacitor-cordova-android-plugins/build"
  "$ROOT_DIR/packages/mobile-native/android/build"
)

cleanup() {
  echo "[cleanup] Removing prism-test-* Docker resources, stray test processes, mobile build outputs & .prism-test-data..."
  local ids
  ids="$(docker ps -aq --filter name=prism-test- 2>/dev/null || true)"
  [ -n "$ids" ] && docker rm -f -v $ids >/dev/null 2>&1 || true
  ids="$(docker network ls -q --filter name=prism-test 2>/dev/null || true)"
  [ -n "$ids" ] && docker network rm $ids >/dev/null 2>&1 || true
  ids="$(docker volume ls -q --filter name=prism-test 2>/dev/null || true)"
  [ -n "$ids" ] && docker volume rm -f $ids >/dev/null 2>&1 || true
  if [ -x "$ROOT_DIR/apps/mobile/android/gradlew" ]; then
    (cd "$ROOT_DIR/apps/mobile/android" && ./gradlew --stop >/dev/null 2>&1) || true
  fi
  rm -rf "${MOBILE_BUILD_DIRS[@]}" "$TEST_DATA_DIR"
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

echo "=================================================================="
echo "=== PHASE 1: full acceptance suite                             ==="
echo "=== (clippy, codegen, typecheck/test/build, Docker PG16 + MinIO ==="
echo "===  Rust workspace, Tauri desktop, public-domain inode check,  ==="
echo "===  Phase 1 Playwright E2E)                                   ==="
echo "=================================================================="
bash tests/e2e/run_phase1_acceptance.sh

echo "=== P2.1 OpenAPI -> TypeScript contract is committed and current ==="
pnpm generate:api
git diff --exit-code -- packages/api-client/src/generated.ts

echo "=== P2.2 PrismCrypt v1 cross-language vectors match the Rust reference ==="
cargo test -p prism-crypto --test cross_language_vectors

echo "=== P2.3 Headless Playwright E2E: all 6 media types (Watch/Listen/Read/Import All) ==="
echo "===      + Direct Encrypted S3 video/audio/EPUB/ranged PDF via Docker MinIO       ==="
cargo build --bin prism-worker
PRISM_TEST_DATA_DIR="$TEST_DATA_DIR" python3 tests/e2e/run_phase2_web_e2e.py
disk_check "after Phase 2 web E2E"

echo "=== P2.4 Swift PrismNativeCore: Rust vectors bit-for-bit + loopback 206 + offline vault ==="
swift test \
  --package-path packages/mobile-native/ios/PrismNativeCore \
  --scratch-path "$TEST_DATA_DIR/swift-build"

echo "=== P2.5 Headless iOS Simulator xcodebuild (Simulator is never booted) ==="
PRISM_IOS_DERIVED_DATA="$TEST_DATA_DIR/ios-derived-data" sh apps/mobile/scripts/build-ios-simulator.sh
disk_check "after iOS build"

echo "=== P2.6 Android: Kotlin PrismCrypt vectors + loopback JVM tests + assembleDebug (no emulator) ==="
sh apps/mobile/scripts/build-android.sh
test -s apps/mobile/android/app/build/outputs/apk/debug/app-debug.apk
disk_check "after Android build"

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
if [ -e "$TEST_DATA_DIR" ]; then
  echo "AUDIT FAIL: $TEST_DATA_DIR still exists" >&2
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
if [ -n "$GIT_STATUS_AFTER" ]; then
  echo "[audit] note: working tree had uncommitted changes before the run (unchanged by it)."
else
  echo "[audit] git status clean"
fi
echo "[audit] 0 prism-test Docker containers/volumes/networks, 0 stray worker/relay/embedded-PG processes, .prism-test-data removed"

echo "=== ALL PHASE 1 + PHASE 2 ACCEPTANCE CHECKS PASSED! ==="
