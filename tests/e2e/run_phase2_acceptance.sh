#!/usr/bin/env bash
# Prism Phase 2 end-to-end acceptance: re-runs the complete Phase 1 suite, then every Phase 2 check
# (all 6 media types on Web, Swift + Kotlin PrismCrypt v1 cross-language vectors, headless iOS
# xcodebuild, Android build) and finishes with a mandatory resource / disk cleanup audit.
# Everything runs headless: no browser windows, no Simulator/emulator, no foreground apps.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT_DIR"

echo "=================================================================="
echo "=== PHASE 1: full acceptance suite                             ==="
echo "=== (clippy, codegen, typecheck/test/build, Docker PG16 + MinIO ==="
echo "===  Rust workspace, Tauri desktop, public-domain inode check,  ==="
echo "===  Phase 1 Playwright E2E)                                   ==="
echo "=================================================================="
bash tests/e2e/run_phase1_acceptance.sh

source tests/e2e/acceptance_fixtures.sh

echo "=== P2.1 OpenAPI -> TypeScript contract is committed and current ==="
pnpm check:api
git diff --exit-code -- packages/api-client/openapi.json packages/api-client/src/generated.ts

echo "=== P2.2 PrismCrypt v1 cross-language vectors match the Rust reference ==="
cargo test -p prism-crypto --test cross_language_vectors

echo "=== P2.3 Headless Playwright E2E: all 6 media types (Watch/Listen/Read/Import All) ==="
echo "===      + Direct Encrypted S3 video/audio/EPUB/ranged PDF via Docker MinIO       ==="
build_acceptance_worker
python3 tests/e2e/run_phase2_web_e2e.py
disk_check "after Phase 2 web E2E"

echo "=== P2.4 Swift PrismNativeCore: Rust vectors bit-for-bit + loopback 206 + offline vault ==="
swift test \
  --package-path packages/mobile-native/ios/PrismNativeCore \
  --scratch-path "$TEST_DATA_DIR/swift-build"

echo "=== P2.5 Headless iOS Simulator xcodebuild (Simulator is never booted) ==="
PRISM_IOS_DERIVED_DATA="$TEST_DATA_DIR/ios-derived-data" sh apps/mobile/scripts/build-ios-simulator.sh
disk_check "after iOS build"

echo "=== P2.6 Android: Kotlin PrismCrypt vectors + loopback JVM tests + assembleDebug (no emulator) ==="
build_acceptance_android
test -s "$TEST_DATA_DIR/android/app/outputs/apk/debug/app-debug.apk"
disk_check "after Android build"

echo "=== FINAL: mandatory cleanup audit ==="
finish_acceptance

echo "=== ALL PHASE 1 + PHASE 2 ACCEPTANCE CHECKS PASSED! ==="
