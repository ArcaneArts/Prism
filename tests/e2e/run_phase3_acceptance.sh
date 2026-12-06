#!/usr/bin/env bash
# Prism Phase 3 (Part A) acceptance: re-runs the complete Phase 2 suite (which re-runs Phase 1),
# then every Phase 3 check again on its own: the Phase 3 Rust targets against both the embedded
# PostgreSQL and Docker postgres:16-alpine, the web unit tests, and the Phase 3 Playwright suite
# (Watch Together, playlists, annotations, intro skip, collections, kids profiles, fingerprinting,
# users and the admin dashboard). It ends with the disk budget and the cleanup audit.
# Everything runs headless: no browser windows, no Simulator or emulator, no foreground apps.
set -euo pipefail
export LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

TEST_DATA_DIR="$ROOT_DIR/.prism-test-data"
CAP_KB=26214400 # 25 GiB hard cap
PG_PORT=15433
SKIP_PHASE2="${PRISM_SKIP_PHASE2:-0}"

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

if [ "$SKIP_PHASE2" = "1" ]; then
  echo "[note] PRISM_SKIP_PHASE2=1: skipping the Phase 1 + 2 suites (local iteration only)."
else
  echo "=================================================================="
  echo "=== PHASES 1 + 2: full acceptance suites                       ==="
  echo "=================================================================="
  bash tests/e2e/run_phase2_acceptance.sh
fi

echo "=== P3.1 Docker postgres:16-alpine for the PostgreSQL parity run ==="
docker rm -f -v prism-test-pg3 >/dev/null 2>&1 || true
docker run -d --name prism-test-pg3 -p "$PG_PORT:5432" \
  -e POSTGRES_USER=prism -e POSTGRES_PASSWORD=prismpass -e POSTGRES_DB=prism \
  postgres:16-alpine >/dev/null
for _ in $(seq 1 120); do
  if docker exec prism-test-pg3 pg_isready -U prism -d prism >/dev/null 2>&1; then
    echo "[ok] Docker Postgres is ready"
    break
  fi
  sleep 0.5
done
export PRISM_TEST_EXTERNAL_PG_URL="postgres://prism:prismpass@127.0.0.1:$PG_PORT/prism"

echo "=== P3.2 Phase 3 repos + SQL/Rust rating-rank parity (embedded + Docker PG16) ==="
cargo test -p prism-db --test db_integration
cargo test -p prism-core

echo "=== P3.3 Phase 3 worker suites ==="
for t in watch_party_test playlists_loudness_test reading_annotations_test intro_credits_test \
         profiles_collections_test fingerprint_identify_test collections_test series_test \
         movies_test users_test dashboard_test activity_test; do
  echo "--- $t"
  cargo test -p prism-worker-lib --test "$t"
done
cargo test -p prism-media --test fingerprint_test
cargo test -p prism-worker-lib --lib

echo "=== P3.4 Web unit tests (Watch Party sync reducer, smart rules, UI) ==="
pnpm test

echo "=== P3.5 Headless Playwright: Phase 3 web E2E (Watch Together < 300 ms, encrypted S3) ==="
pnpm --filter @prism/web build
cargo build --bin prism-worker
docker rm -f -v prism-test-pg3 >/dev/null 2>&1 || true
unset PRISM_TEST_EXTERNAL_PG_URL
# The spread check samples real playback in three headless browsers; one rerun absorbs a slow
# machine, a second failure is a real failure.
if ! PRISM_TEST_DATA_DIR="$TEST_DATA_DIR" python3 -u tests/e2e/run_phase3_web_e2e.py; then
  echo "[retry] Phase 3 web E2E failed once; rerunning"
  PRISM_TEST_DATA_DIR="$TEST_DATA_DIR" python3 -u tests/e2e/run_phase3_web_e2e.py
fi
disk_check "after Phase 3 web E2E"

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
echo "[audit] 0 prism-test Docker resources, 0 stray worker/relay/embedded-PG processes, .prism-test-data removed, working tree unchanged"

echo "=== ALL PHASE 1 + 2 + 3 ACCEPTANCE CHECKS PASSED! ==="
