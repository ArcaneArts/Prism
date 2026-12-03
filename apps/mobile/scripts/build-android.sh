#!/bin/sh
# Headless Android build/test for Prism Mobile (no emulator is started).
#   sh scripts/build-android.sh         -> assembleDebug + plugin JVM unit tests
#   sh scripts/build-android.sh test    -> plugin JVM unit tests only (Rust cross-language vectors)
set -eu
cd "$(dirname "$0")/.."
# Regenerate gitignored native glue (plugin registry, Cordova shim, web assets) from @prism/web dist.
pnpm exec cap sync android
cd android

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
if [ ! -f local.properties ]; then
  printf 'sdk.dir=%s\n' "$SDK" > local.properties
fi

if [ "${1:-}" = "test" ]; then
  ./gradlew --no-daemon --console=plain :prism-mobile-native:testDebugUnitTest
else
  ./gradlew --no-daemon --console=plain :prism-mobile-native:testDebugUnitTest :app:assembleDebug
fi
