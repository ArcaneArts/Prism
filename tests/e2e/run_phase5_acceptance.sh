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

SKIP_PHASE4="${PRISM_SKIP_PHASE4:-0}"
if [ "$SKIP_PHASE4" = "1" ]; then
  echo "[note] PRISM_SKIP_PHASE4=1: skipping the Phase 1-4 suites (local iteration only)."
else
  echo "=================================================================="
  echo "=== PHASES 1-4: full acceptance suites                         ==="
  echo "=================================================================="
  bash tests/e2e/run_phase4_acceptance.sh
fi

source tests/e2e/acceptance_fixtures.sh

echo "=== P5.1 Workspace clippy (-D warnings) & cargo test --workspace ==="
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

echo "=== P5.2 Docker MinIO for Phase 5 S3 suites (Cast receiver, S3 ingest, encrypted sidecars) ==="
start_minio

for t in cast_receiver_test s3_ingest_test sidecar_subtitles_test; do
  echo "--- $t (with MinIO)"
  PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:$MINIO_PORT" \
  PRISM_TEST_MINIO_BUCKET="prism-p5-${t//_/-}" \
  PRISM_TEST_MINIO_ACCESS_KEY="prismminio" \
  PRISM_TEST_MINIO_SECRET_KEY="prismminiosecret" \
    cargo test -p prism-worker-lib --test "$t"
done
docker rm -fv "$MINIO_ID" >/dev/null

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
build_acceptance_worker
python3 -u tests/e2e/run_phase5_web_e2e.py
disk_check "after Phase 5 web E2E"

echo "=== FINAL: mandatory cleanup audit ==="
finish_acceptance

echo "=== PHASE 5 ACCEPTANCE CHECKS PASSED! ==="
