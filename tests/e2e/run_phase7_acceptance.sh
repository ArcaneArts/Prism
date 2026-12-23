#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8 PYTHONDONTWRITEBYTECODE=1
unset PYTHONOPTIMIZE PRISM_SKIP_PHASE2 PRISM_SKIP_PHASE3 PRISM_SKIP_PHASE4 PRISM_SKIP_PHASE5

case "$*" in
  '')
    echo '=== Phases 1-6: full acceptance ==='
    bash tests/e2e/run_phase6_acceptance.sh
    ;;
  --phase7-only) echo '[local] Phase 7 only. This does not verify Phases 1-6.' ;;
  *) echo "Usage: bash $0 [--phase7-only]" >&2; exit 2 ;;
esac

echo '=== P7.1: concurrent web builds, worker isolation and cleanup ==='
bash tests/e2e/test_acceptance_fixtures.sh

echo '=== P7.2: restart, interrupted conversions, replay and scratch recovery ==='
bash tests/e2e/run_phase7_recovery_e2e.sh

source tests/e2e/acceptance_fixtures.sh
echo '=== P7.3: generated contracts, fMP4 output and catalog latency ==='
pnpm check:api
cargo test --locked -p prism-transcode
cargo test --locked -p prism-worker-lib --test perf_probe_test -- --ignored --nocapture
disk_check 'after catalog probe'

echo '=== P7.3a: overlapping sources, upload recovery and remote playback ==='
start_minio
PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:$MINIO_PORT" \
PRISM_TEST_MINIO_ACCESS_KEY=prismminio PRISM_TEST_MINIO_SECRET_KEY=prismminiosecret \
  cargo test --locked -p prism-worker-lib --test source_attachment_test --test upload_access_test \
    --test multipart_upload_test --test upload_cleanup_test --test remote_transcode_test \
    --test audio_selection_test --test launch_and_renew_test -- --test-threads=2
disk_check 'after overlapping sources and uploads'

echo '=== P7.3: populated worker upgrades on managed and external PostgreSQL ==='
start_postgres
docker exec "$PG_ID" createdb -U prism upgrade
PRISM_TEST_UPGRADE_DATABASE_URL="postgres://prism:prismpass@127.0.0.1:$PG_PORT/upgrade" \
  cargo test --locked -p prism-worker-lib --test transcode_settings_test populated_upgrade -- --include-ignored --nocapture

echo '=== P7.3: sealed restore, failure recovery and encrypted media on managed and external PostgreSQL ==='
docker exec "$PG_ID" createdb -U prism restore_retry
PRISM_TEST_RESTORE_DATABASE_URL="postgres://prism:prismpass@127.0.0.1:$PG_PORT/restore_retry" \
  cargo test --locked -p prism-cli --test restore_failure_test
PRISM_TEST_RESTORE_DATABASE_URL="postgres://prism:prismpass@127.0.0.1:$PG_PORT/prism" \
PRISM_TEST_MINIO_ENDPOINT="http://127.0.0.1:$MINIO_PORT" \
PRISM_TEST_MINIO_ACCESS_KEY=prismminio PRISM_TEST_MINIO_SECRET_KEY=prismminiosecret \
  cargo test --locked -p prism-cli --test roundtrip_test -- --nocapture
docker rm -fv "$PG_ID" "$MINIO_ID" >/dev/null
disk_check 'after backup and restore'

echo '=== P7.3b: live player authorization and expiry ==='
cargo test --locked -p prism-worker-lib --lib dashboard::players
cargo test --locked -p prism-relay --test relay_e2e
cargo test --locked -p prism-worker-lib --test watch_party_access_test

echo '=== P7.4: desktop playback, window pixels, tray lifecycle and player bridge ==='
desktop=apps/desktop/src-tauri/Cargo.toml
(
  if [[ -n "${PRISM_TEST_LIBMPV_PATH:-}" ]]; then
    export PRISM_LIBMPV_PATH="$PRISM_TEST_LIBMPV_PATH"
    if [[ "$OSTYPE" == darwin* ]]; then
      DYLD_FALLBACK_LIBRARY_PATH="$(dirname "$PRISM_LIBMPV_PATH")${DYLD_FALLBACK_LIBRARY_PATH:+:$DYLD_FALLBACK_LIBRARY_PATH}"
      export DYLD_FALLBACK_LIBRARY_PATH
    fi
  fi
  cargo test --locked --manifest-path "$desktop" --test mpv_headless -- --nocapture
  if [[ "$OSTYPE" == darwin* ]]; then
    cargo run --locked --manifest-path "$desktop" --example mpv_window
    cargo build --locked --manifest-path "$desktop" --example tray_lifecycle
    python3 -Bu tests/e2e/desktop_tray.py
    disk_check 'after desktop tray restart and quit'
  else
    echo '[platform] The window and tray tests use AppKit on macOS only.'
  fi
)
cargo build --locked --manifest-path "$desktop" --example mpv_bridge

echo '=== P7.5: embedded worker, Chromium, WebKit, real libmpv and MinIO ==='
build_acceptance_worker
cargo build --locked -p prism-relay --bin prism-relay
cargo build --locked -p prism-cli --bin prism
run_browser() {
  echo "--- $*"
  python3 -Bu "$@"
  disk_check "$*"
}

for suite in tests/e2e/run_phase7_*_e2e.py; do
  case "$suite" in
    *_encoder_e2e.py|*_channels_e2e.py|*_car_e2e.py)
      set -- "$suite"
      if [[ "$suite" == *_encoder_e2e.py && -n "${PRISM_TEST_HARDWARE:-}" ]]; then
        set -- "$@" --require-hardware "$PRISM_TEST_HARDWARE"
      fi
      run_browser "$@"
      run_browser "$@" --s3
      ;;
    *) run_browser "$suite" ;;
  esac
done
finish_acceptance
echo '=== PHASE 7 CHECKS PASSED! ==='
