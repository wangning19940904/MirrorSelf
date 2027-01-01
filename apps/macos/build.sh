#!/usr/bin/env bash
# Builds apps/macos/build/MirrorSelf.app: the SwiftUI app plus the mirrorself
# binary it runs (`mirrorself serve`) in Contents/Helpers. Signed ad hoc for
# local use.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
app="$here/build/MirrorSelf.app"

# Use Xcode's macOS SDK when the selected developer directory has no usable one.
if ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1; then
  xcode="$(ls -d /Applications/Xcode*.app 2>/dev/null | sort | tail -n 1)"
  if [[ -n "$xcode" ]]; then
    export DEVELOPER_DIR="$xcode/Contents/Developer"
    export SDKROOT="$DEVELOPER_DIR/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"
  fi
fi

echo "==> mirrorself (cargo build --release)"
cargo build --release --manifest-path "$root/Cargo.toml" -p mirrorself-cli

echo "==> MirrorSelf.app (swift build -c release)"
swift build -c release --package-path "$here"
bin="$(swift build -c release --package-path "$here" --show-bin-path)"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
cp "$here/Resources/Info.plist" "$app/Contents/Info.plist"
[[ -f "$here/Resources/AppIcon.icns" ]] && cp "$here/Resources/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
cp "$bin/MirrorSelf" "$app/Contents/MacOS/MirrorSelf"
# Helpers, not MacOS: on a case-insensitive volume "mirrorself" and
# "MirrorSelf" would be the same file.
cp "$root/target/release/mirrorself" "$app/Contents/Helpers/mirrorself"

codesign --force --sign - "$app/Contents/Helpers/mirrorself"
codesign --force --sign - "$app"

echo "Built $app"
echo "Open it with: open \"$app\""
