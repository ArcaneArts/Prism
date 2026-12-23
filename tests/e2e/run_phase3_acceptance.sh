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

SKIP_PHASE2="${PRISM_SKIP_PHASE2:-0}"
if [ "$SKIP_PHASE2" = "1" ]; then
  echo "[note] PRISM_SKIP_PHASE2=1: skipping the Phase 1 + 2 suites (local iteration only)."
else
  echo "=================================================================="
  echo "=== PHASES 1 + 2: full acceptance suites                       ==="
  echo "=================================================================="
  bash tests/e2e/run_phase2_acceptance.sh
fi

source tests/e2e/acceptance_fixtures.sh

echo "=== P3.1 Docker postgres:16-alpine for the PostgreSQL parity run ==="
start_postgres
export PRISM_TEST_EXTERNAL_PG_URL="postgres://prism:prismpass@127.0.0.1:$PG_PORT/prism"

echo "=== P3.2 Phase 3 repos + SQL/Rust rating-rank parity (embedded + Docker PG16) ==="
cargo test -p prism-db --test db_integration --test reading_profile_migration_test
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
build_acceptance_worker
docker rm -fv "$PG_ID" >/dev/null
unset PRISM_TEST_EXTERNAL_PG_URL
# The spread check samples real playback in three headless browsers; one rerun absorbs a slow
# machine, a second failure is a real failure.
if ! python3 -u tests/e2e/run_phase3_web_e2e.py; then
  echo "[retry] Phase 3 web E2E failed once; rerunning"
  python3 -u tests/e2e/run_phase3_web_e2e.py
fi
disk_check "after Phase 3 web E2E"

echo "=== FINAL: mandatory cleanup audit ==="
finish_acceptance

echo "=== PHASE 3 ACCEPTANCE CHECKS PASSED! ==="
