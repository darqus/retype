#!/usr/bin/env bash
# Build an ad-hoc signed Retype.app bundle. Run on macOS.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$root/dist/Retype.app"

cargo build --release -p retype-app-macos --manifest-path "$root/Cargo.toml"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$root/target/release/retype-mac" "$app/Contents/MacOS/retype-mac"
cp "$root/packaging/macos/Info.plist" "$app/Contents/Info.plist"
chmod +x "$app/Contents/MacOS/retype-mac"

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$app"
fi

echo "$app"
