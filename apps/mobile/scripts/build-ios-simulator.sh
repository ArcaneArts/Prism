#!/bin/sh
# Headless iOS Simulator build for Prism Mobile. Never boots or opens Simulator.app.
set -eu
cd "$(dirname "$0")/.."
# Regenerate gitignored native glue (plugin registry, Cordova shim, web assets) from @prism/web dist.
pnpm exec cap sync ios
cd ios
xcodebuild \
  -project App/App.xcodeproj \
  -scheme App \
  -configuration Debug \
  -sdk iphonesimulator \
  -destination 'generic/platform=iOS Simulator' \
  -derivedDataPath "${PRISM_IOS_DERIVED_DATA:-DerivedData}" \
  CODE_SIGNING_ALLOWED=NO \
  build
