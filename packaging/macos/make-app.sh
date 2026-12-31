#!/usr/bin/env bash
# Build an ad-hoc signed Retype.app bundle. Run on macOS.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$root/dist/Retype.app"
target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$root/Cargo.toml" 2>/dev/null |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null ||
    echo "${CARGO_TARGET_DIR:-$root/target}")
VERSION="${RETYPE_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}"

cargo build --release -p retype-app-macos --manifest-path "$root/Cargo.toml"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target_dir/release/retype-mac" "$app/Contents/MacOS/retype-mac"
cp "$root/packaging/macos/Info.plist" "$app/Contents/Info.plist"
PlistBuddy="/usr/libexec/PlistBuddy"
if [ -x "$PlistBuddy" ]; then
    "$PlistBuddy" -c "Set :CFBundleShortVersionString $VERSION" "$app/Contents/Info.plist"
    "$PlistBuddy" -c "Set :CFBundleVersion $VERSION" "$app/Contents/Info.plist"
fi
chmod +x "$app/Contents/MacOS/retype-mac"

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$app"
fi

echo "$app"
