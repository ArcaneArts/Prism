#!/usr/bin/env bash
# Prism Phase 5 acceptance: re-runs the complete Phase 4 suite (which re-runs Phases 1, 2 and 3,
# including Android, iOS Simulator and Apple TV builds/tests), then every Phase 5 check on its own:
#   - workspace clippy (`-D warnings`) and `cargo test --workspace`;
#   - Phase 5 MinIO-backed worker suites (`cast_receiver_test`, `s3_ingest_test`,
#     `sidecar_subtitles_test`) plus `summary_enrichment_test`, `pending_sidecars_test` and
#     `user_item_prefs_test`;
#   - TypeScript typecheck, Vitest workspace tests and web build (including the Cast receiver SW);
#   - iOS Info.plist checks for CarPlay and BGTaskScheduler offline sync;
#   - the full Phase 5 Playwright E2E suite (custom Cast receiver with 0 worker media bytes,
#     AirPlay from Listen + Media Session, live Swift background offline sync against MinIO,
#     mpv sidecar subtitles, Cycle 0 UX fixes, global search + trickplay seek-bar previews,
#     Up Next episode countdown + per-book speed and skip silence).
# Ends with the disk budget (< 25 GiB) and mandatory cleanup audit.
set -euo pipefail
export LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

TEST_DATA_DIR="$ROOT_DIR/.prism-test-data"
CAP_KB=26214400 # 25 GiB hard cap
MINIO_PORT=19005
SKIP_PHASE4="${PRISM_SKIP_PHASE4:-0}"

cleanup() {
  echo "[cleanup] Removing prism-test-* Docker resources and .prism-test-data..."
  local ids
  ids="$(docker ps -aq --filter name=prism-test- 2>/dev/null || true)"
  [ -n "$ids" ] && docker rm -f -v $ids >/dev/null 2>&1 || true
  ids="$(docker network ls -q --filter name=prism-test 2>/dev/null || true)"
  [ -n "$ids" ] && docker network rm $ids >/dev/null 2>&1 || true
  ids="$(docker volume ls -q --filter name=prism-test 2>/dev/null || true)"
  [ -n "$ids" ] && docker volume rm -f $ids >/dev/null 2>&1 || true
  rm -rf "$TEST_DATA_DIR"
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

if [ "$SKIP_PHASE4" = "1" ]; then
  echo "[note] PRISM_SKIP_PHASE4=1: skipping the Phase 1-4 suites (local iteration only)."
else
  echo "=================================================================="
  echo "=== PHASES 1-4: full acceptance suites                         ==="
  echo "=================================================================="
  bash tests/e2e/run_phase4_acceptance.sh
fi

echo "=== P5.1 Workspace clippy (-D warnings) & cargo test --workspace ==="
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

echo "=== P5.2 Docker MinIO for Phase 5 S3 suites (Cast receiver, S3 ingest, encrypted sidecars) ==="
docker rm -f -v prism-test-minio5 >/dev/null 2>&1 || true
docker run -d --name prism-test-minio5 -p "$MINIO_PORT:9000" \
  -e MINIO_ROOT_USER=prismminio -e MINIO_ROOT_PASSWORD=prismminiosecret \
  cgr.dev/chainguard/minio:latest server /tmp/minio-data >/dev/null
for _ in $(seq 1 120); do
  if curl -sf "http://127.0.0.1:$MINIO_PORT/minio/health/live" >/dev/null; then
    echo "[ok] MinIO is ready"
    break
  fi
  sleep 0.5
done

for t in cast_receiver_test s3_ingest_test sidecar_subtitles_test; do
  echo "--- $t (with MinIO)"
  PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:$MINIO_PORT" \
  PRISM_TEST_MINIO_BUCKET="prism-p5-${t//_/-}" \
  PRISM_TEST_MINIO_ACCESS_KEY="prismminio" \
  PRISM_TEST_MINIO_SECRET_KEY="prismminiosecret" \
    cargo test -p prism-worker-lib --test "$t"
done
docker rm -f -v prism-test-minio5 >/dev/null 2>&1 || true

for t in summary_enrichment_test pending_sidecars_test user_item_prefs_test; do
  echo "--- $t"
  cargo test -p prism-worker-lib --test "$t"
done

echo "=== P5.3 TypeScript typecheck, Vitest workspace tests & web build ==="
pnpm typecheck
pnpm test
pnpm --filter @prism/web build

echo "=== P5.4 iOS Info.plist checks (CarPlay + BGTaskScheduler offline sync) ==="
IOS_PLIST="apps/mobile/ios/App/App/Info.plist"
for want in art.arcane.prism.offline-sync BGTaskSchedulerPermittedIdentifiers \
            PrismCarPlaySceneDelegate CPTemplateApplicationSceneSessionRoleApplication processing; do
  if ! grep -q "$want" "$IOS_PLIST"; then
    echo "ERROR: $IOS_PLIST is missing $want" >&2
    exit 1
  fi
done
echo "[ok] iOS Info.plist has CarPlay scene delegate and BGTaskScheduler offline sync entries"

echo "=== P5.5 Rebuild prism-worker with embedded web dist & run full Phase 5 Playwright E2E ==="
cargo build --bin prism-worker
PRISM_TEST_DATA_DIR="$TEST_DATA_DIR" python3 -u tests/e2e/run_phase5_web_e2e.py
disk_check "after Phase 5 web E2E"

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
echo "[audit] 0 prism-test Docker resources, 0 stray worker/relay/embedded-PG processes, test data removed, working tree unchanged"

echo "=== ALL PHASE 1 + 2 + 3 + 4 + 5 ACCEPTANCE CHECKS PASSED! ==="
