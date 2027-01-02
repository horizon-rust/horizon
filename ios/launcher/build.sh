#!/bin/sh
# Builds the launcher for the iOS Simulator: target/ios-sim/HorizonLauncher.app. No Xcode project,
# signing or team needed. Install and start it with
#   xcrun simctl install booted target/ios-sim/HorizonLauncher.app
#   xcrun simctl launch --console-pty booted dev.horizon.launcher.sim
# It is the desktop launcher's own program: GPUI starts UIKit, so there is no Swift in it.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
[ -n "${DEVELOPER_DIR:-}" ] || export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
export IPHONEOS_DEPLOYMENT_TARGET=17.0
target=aarch64-apple-ios-sim
cd "$root/launcher"
cargo build --bin horizon-launcher --target "$target" --target-dir "$root/launcher/target"

app="$root/target/ios-sim/HorizonLauncher.app"
rm -rf "$app"
mkdir -p "$app"
cp "$root/ios/launcher/Info.plist" "$app/Info.plist"
cp "target/$target/debug/horizon-launcher" "$app/HorizonLauncher"
codesign --force --sign - "$app"
echo "$app"
