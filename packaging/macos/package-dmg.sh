#!/usr/bin/env bash
# Package dist/Retype.app into a macOS DMG and a zip for release/updates.
#
# Prints the created paths, one per line.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
app="${RETYPE_APP:-$root/dist/Retype.app}"
version="${RETYPE_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}"

if [ ! -d "$app" ]; then
    echo "missing app bundle: $app (run packaging/macos/make-app.sh first)" >&2
    exit 1
fi
binary="$app/Contents/MacOS/retype-mac"
if [ ! -x "$binary" ]; then
    echo "missing executable: $binary" >&2
    exit 1
fi

archs="$(lipo -archs "$binary" 2>/dev/null || echo unknown)"
case "$archs" in
    *arm64*x86_64* | *x86_64*arm64*) label="universal" ;;
    *arm64*) label="arm64" ;;
    *x86_64*) label="x86_64" ;;
    *) label="$archs" ;;
esac

out_dir="$root/dist"
zip="$out_dir/Retype-${version}-macos-${label}.zip"
dmg="$out_dir/Retype-${version}-macos-${label}.dmg"
mkdir -p "$out_dir"
rm -f "$zip" "$dmg"

ditto -c -k --keepParent "$app" "$zip"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
cp -R "$app" "$stage/Retype.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "Retype $version" -srcfolder "$stage" -ov -format UDZO "$dmg" >/dev/null

identity="${RETYPE_CODESIGN_IDENTITY:-}"
if [ -n "$identity" ] && [ "$identity" != "-" ] && command -v codesign >/dev/null 2>&1; then
    codesign --force --timestamp --sign "$identity" "$dmg"
fi

echo "$zip"
echo "$dmg"
