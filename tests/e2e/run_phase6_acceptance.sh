#!/usr/bin/env bash
# Prism Phase 6 acceptance: re-runs the complete Phase 5 suite (which re-runs Phases 1-4,
# including Android, iOS Simulator and Apple TV builds and tests), then every Phase 6 check:
#   - the Phase 6 worker suites: the filtered event socket, per-profile state and newest-wins
#     progress, video names v2, extras and missing episodes, audiobook / podcast / lyrics
#     metadata, the review tools, and resume on launch with link renewal (against Docker MinIO),
#     plus the S3 video probe in `s3_ingest_test`;
#   - the 0013 migration on existing rows, the new listen providers and the parser unit tests;
#   - the identification benchmark (TMDB-key and keyless runs against local mocks), which fails
#     when any kind has more wrongly filed answers than tests/fixtures/identification/baseline.json;
#   - TypeScript typecheck, Vitest workspace tests and the web build;
#   - the full Phase 6 Playwright E2E (live sync, offline replay, episode names, extras and
#     missing episodes, listen metadata, review tools, resume on launch, link renewal, scrubbing,
#     the UI audit fixes and first-run setup).
# Ends with the disk budget (< 25 GiB) and the cleanup audit.
#
# PRISM_SKIP_PHASE5=1 skips the Phase 1-5 suites while iterating locally; a real acceptance run
# leaves it unset. PRISM_P6_SHOTS=<dir> makes the web E2E save its screenshots there.
set -euo pipefail
export LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

TEST_DATA_DIR="$ROOT_DIR/.prism-test-data"
CAP_KB=26214400 # 25 GiB hard cap
MINIO_PORT=19006
SKIP_PHASE5="${PRISM_SKIP_PHASE5:-0}"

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

if [ "$SKIP_PHASE5" = "1" ]; then
  echo "[note] PRISM_SKIP_PHASE5=1: skipping the Phase 1-5 suites (local iteration only)."
else
  echo "=================================================================="
  echo "=== PHASES 1-5: full acceptance suites                         ==="
  echo "=================================================================="
  bash tests/e2e/run_phase5_acceptance.sh
fi

echo "=== P6.1 Phase 6 clippy (-D warnings) ==="
cargo clippy -p prism-core -p prism-protocol -p prism-media -p prism-db -p prism-worker-lib \
  -p prism-worker -p prism-cli --tests -- -D warnings

echo "=== P6.2 Phase 6 suites against Docker MinIO (link renewal, S3 video probing) ==="
docker rm -f -v prism-test-minio6 >/dev/null 2>&1 || true
docker run -d --name prism-test-minio6 -p "$MINIO_PORT:9000" \
  -e MINIO_ROOT_USER=prismminio -e MINIO_ROOT_PASSWORD=prismminiosecret \
  cgr.dev/chainguard/minio:latest server /tmp/minio-data >/dev/null
for _ in $(seq 1 120); do
  if curl -sf "http://127.0.0.1:$MINIO_PORT/minio/health/live" >/dev/null; then
    echo "[ok] MinIO is ready"
    break
  fi
  sleep 0.5
done

for t in launch_and_renew_test s3_ingest_test; do
  echo "--- $t (with MinIO)"
  PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:$MINIO_PORT" \
  PRISM_TEST_MINIO_BUCKET="prism-p6-${t//_/-}" \
  PRISM_TEST_MINIO_ACCESS_KEY="prismminio" \
  PRISM_TEST_MINIO_SECRET_KEY="prismminiosecret" \
    cargo test -p prism-worker-lib --test "$t"
done
docker rm -f -v prism-test-minio6 >/dev/null 2>&1 || true

echo "=== P6.3 Phase 6 worker, database and provider suites ==="
for t in events_test profile_state_test episode_names_test extras_missing_test \
         listen_metadata_test review_tools_test activity_test offline_test; do
  echo "--- $t"
  cargo test -p prism-worker-lib --test "$t"
done
cargo test -p prism-db --test profile_state_migration_test
cargo test -p prism-media --test listen_providers_test
cargo test -p prism-media --lib
cargo test -p prism-core --lib
cargo test -p prism-worker-lib --lib

echo "=== P6.4 Identification benchmark (TMDB key and keyless, against local mocks) ==="
mkdir -p "$TEST_DATA_DIR"
PRISM_BENCH_REPORT="$TEST_DATA_DIR/identification-bench.md" \
  cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture
echo "--- benchmark report"
cat "$TEST_DATA_DIR/identification-bench.md"

echo "=== P6.5 TypeScript typecheck, Vitest workspace tests & web build ==="
pnpm typecheck
pnpm test
pnpm --filter @prism/web build

echo "=== P6.6 Rebuild prism-worker with the embedded web dist & run the full Phase 6 Playwright E2E ==="
cargo build --bin prism-worker
PRISM_TEST_DATA_DIR="$TEST_DATA_DIR" python3 -u tests/e2e/run_phase6_web_e2e.py
disk_check "after Phase 6 web E2E"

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

echo "=== ALL PHASE 1 + 2 + 3 + 4 + 5 + 6 ACCEPTANCE CHECKS PASSED! ==="
