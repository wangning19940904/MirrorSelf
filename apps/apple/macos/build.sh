#!/usr/bin/env bash
# Builds apps/apple/macos/build/MirrorSelf.app: the SwiftUI app plus the
# mirrorself binary it runs (`mirrorself serve`) in Contents/Helpers. Signed ad
# hoc for local use.
#
#   MIRRORSELF_BIN   a ready-made server binary; without it, cargo builds one
#   BUNDLE_ID        another bundle id, for a copy with its own settings and
#                    Keychain items next to the real app
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
app="$here/build/MirrorSelf.app"

# Use Xcode's macOS SDK when the selected developer directory has no usable one.
if ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1; then
  xcode="$(ls -d /Applications/Xcode*.app 2>/dev/null | sort | tail -n 1)"
  if [[ -n "$xcode" ]]; then
    export DEVELOPER_DIR="$xcode/Contents/Developer"
    export SDKROOT="$DEVELOPER_DIR/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"
  fi
fi

if [[ -n "${MIRRORSELF_BIN:-}" ]]; then
  server="$MIRRORSELF_BIN"
  [[ -x "$server" ]] || { echo "MIRRORSELF_BIN is not an executable file: $server" >&2; exit 1; }
  echo "==> mirrorself (ready-made: $server)"
else
  echo "==> mirrorself (cargo build --release)"
  cargo build --release --manifest-path "$root/Cargo.toml" -p mirrorself-cli
  server="$root/target/release/mirrorself"
fi

echo "==> MirrorSelf.app (swift build -c release)"
swift build -c release --package-path "$here"
bin="$(swift build -c release --package-path "$here" --show-bin-path)"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
cp "$here/Resources/Info.plist" "$app/Contents/Info.plist"
cp "$here/Resources/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
if [[ -n "${BUNDLE_ID:-}" ]]; then
  plutil -replace CFBundleIdentifier -string "$BUNDLE_ID" "$app/Contents/Info.plist"
fi
cp "$bin/MirrorSelf" "$app/Contents/MacOS/MirrorSelf"
# Helpers, not MacOS: on a case-insensitive volume "mirrorself" and
# "MirrorSelf" would be the same file.
cp "$server" "$app/Contents/Helpers/mirrorself"

codesign --force --sign - "$app/Contents/Helpers/mirrorself"
codesign --force --sign - "$app"

echo "Built $app"
echo "Open it with: open \"$app\""
